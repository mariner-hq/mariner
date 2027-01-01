//! Route definitions for the Mariner API.
//!
//! Each resource module registers its own full paths (identical to the
//! `#[utoipa::path]` annotations, so the served and documented route can never
//! drift); this file only composes them via [`Router::merge`].

pub mod catalog;
pub mod identity;
pub mod media;
pub mod ops;
pub mod social;
pub mod theme;

// Flat re-exports keep the `routes::<name>::…` paths valid now that resources
// live in context directories.
pub use catalog::{
    browse, bulk, collections, enrichment, favorites, genres, home, images, items, libraries,
    markers, music, overrides, people, scan, search, shows, smart_playlists, technical_info,
};
pub use identity::{auth, devices, me, sessions, users};
pub use media::playback_grants;
pub use media::{downloads, hls, playback, serve, stream, subtitles, trickplay};
pub use ops::{
    activity_feed, admin, backups, events, jobs, metrics, scheduled_tasks, settings, system,
    webhooks,
};
pub use social::{party, share};

pub mod dto;
pub mod health;
pub mod locale;
pub mod openapi;
pub mod pagination;

#[cfg(test)]
mod parental_tests;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use futures::StreamExt;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use tower_http::timeout::TimeoutLayer;

/// Deadline for a normal non-streaming API request to produce its response.
///
/// Applies only to the sub-routers in `non_streaming_router`. Media, HLS,
/// download, subtitle and backup response bodies, plus the SSE streams, are
/// merged *after* the timeout layer so an unbounded stream is never killed by
/// a request deadline. `tower-http` answers a timed-out request with `408`.
pub const NON_STREAMING_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Deadline for the admin operations that legitimately fan out over many
/// upstream calls (bulk enrichment preview). Kept separate from the 30 s
/// surface so a 100-target preview is not cut off mid-batch.
pub const LONG_RUNNING_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

/// Build the versioned API sub-router (`/api/v1/...`).
///
/// Direct Apply uses the ordinary budget for authentication and body extraction,
/// then the per-target enrichment deadline through admission. For other routes,
/// ordinary buffered requests get [`NON_STREAMING_REQUEST_TIMEOUT`], the
/// bulk-enrichment admin surface gets [`LONG_RUNNING_REQUEST_TIMEOUT`], and the
/// streaming surface stays outside any deadline.
pub fn router() -> Router<crate::AppState> {
    router_with_shutdown(CancellationToken::new())
}

/// Build the versioned API sub-router with an explicit shutdown token for the
/// streaming-body cancellation middleware.
pub fn router_with_shutdown(shutdown: CancellationToken) -> Router<crate::AppState> {
    Router::new()
        // `Router::layer` applies to the routes added *before* it, so each
        // group carries its own deadline and the streaming group is unbounded.
        .merge(non_streaming_router().layer(TimeoutLayer::with_status_code(
            axum::http::StatusCode::REQUEST_TIMEOUT,
            NON_STREAMING_REQUEST_TIMEOUT,
        )))
        .merge(admin::apply_router())
        .merge(long_running_router().layer(TimeoutLayer::with_status_code(
            axum::http::StatusCode::REQUEST_TIMEOUT,
            LONG_RUNNING_REQUEST_TIMEOUT,
        )))
        .merge(
            streaming_router().layer(axum::middleware::from_fn_with_state(
                shutdown,
                cancel_streaming_bodies,
            )),
        )
}

/// Sub-routers whose handlers answer with a fully-buffered response — the
/// surface that can safely carry a per-request deadline.
fn non_streaming_router() -> Router<crate::AppState> {
    Router::new()
        .merge(health::router())
        .merge(openapi::router())
        .merge(theme::router())
        .merge(locale::router())
        .merge(home::router())
        .merge(browse::router())
        .merge(libraries::router())
        .merge(scan::router())
        .merge(items::router())
        .merge(genres::router())
        .merge(people::router())
        .merge(search::router())
        .merge(smart_playlists::router())
        .merge(collections::router())
        .merge(favorites::router())
        .merge(overrides::router())
        .merge(technical_info::router())
        .merge(markers::router())
        .merge(trickplay::router())
        .merge(shows::router())
        .merge(music::router())
        .merge(playback::router())
        .merge(enrichment::router())
        .merge(images::router())
        .merge(auth::router())
        .merge(me::router())
        .merge(users::router())
        .merge(sessions::router())
        .merge(devices::router())
        .merge(settings::router())
        .merge(system::router())
        .merge(metrics::router())
        .merge(activity_feed::router())
        .merge(webhooks::router())
        .merge(admin::router())
        .merge(scheduled_tasks::router())
        .merge(jobs::router())
}

/// Admin routes that legitimately fan out over many upstream calls and would
/// exceed the ordinary 30 s deadline: the bulk-enrichment preview and its
/// enqueue/pending siblings.
fn long_running_router() -> Router<crate::AppState> {
    Router::new().merge(bulk::router())
}

/// Sub-routers owning at least one response body that streams for an
/// unbounded time: direct play (`stream`), HLS segments (`hls`), subtitle
/// bytes (`subtitles`), cached downloads (`downloads`), guest links
/// (`share`), watch-together SSE (`party`), the viewer SSE feed (`events`),
/// and database snapshot downloads (`backups`).
///
/// Mixed modules stay here wholesale: their ordinary JSON routes simply keep
/// the pre-existing "no request deadline" behaviour, because splitting a
/// module route-by-route would put a deadline one edit away from a stream.
fn streaming_router() -> Router<crate::AppState> {
    Router::new()
        .merge(stream::router())
        .merge(playback_grants::router())
        .merge(hls::router())
        .merge(subtitles::router())
        .merge(downloads::router())
        .merge(party::router())
        .merge(share::router())
        .merge(events::router())
        .merge(backups::router())
}

/// Middleware for the streaming router: every response body observes the shared
/// shutdown token, so a future streaming route cannot forget to wire it.
async fn cancel_streaming_bodies(
    State(shutdown): State<CancellationToken>,
    request: Request,
    next: Next,
) -> Response {
    let response = next.run(request).await;
    cancel_response_on_shutdown(response, shutdown)
}

/// Wrap a response body so shutdown cancellation ends the response promptly.
fn cancel_response_on_shutdown(response: Response, shutdown: CancellationToken) -> Response {
    let (parts, body) = response.into_parts();
    let stream = body.into_data_stream();
    let cancelled = Box::pin(shutdown.cancelled_owned());
    let guarded = futures::stream::unfold(
        (stream, cancelled),
        |(mut stream, mut cancelled)| async move {
            tokio::select! {
                biased;
                _ = cancelled.as_mut() => None,
                item = stream.next() => item.map(|item| (item, (stream, cancelled))),
            }
        },
    );
    Response::from_parts(parts, Body::from_stream(guarded))
}

/// A `Content-Disposition` value that is always safe for
/// `HeaderValue::from_str` (never 500s, never emits a raw control character
/// or stray quote). ASCII names use the quoted `filename` form; non-ASCII
/// names use the RFC 5987 `filename*` form.
pub(crate) fn content_disposition(disposition: &str, filename: &str) -> String {
    if filename.is_ascii() {
        let clean: String = filename
            .chars()
            .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
            .collect();
        format!("{disposition}; filename=\"{clean}\"")
    } else {
        format!(
            "{disposition}; filename=\"download\"; filename*=UTF-8''{}",
            percent_encode_attr_chars(filename)
        )
    }
}

/// Percent-encode a UTF-8 string into the RFC 5987 `attr-char` set.
fn percent_encode_attr_chars(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        let is_attr_char = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            );
        if is_attr_char {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::content_disposition;

    #[test]
    fn content_disposition_is_header_safe_for_non_ascii() {
        let value = content_disposition("inline", "café.mkv");
        assert!(value.contains("filename*=UTF-8''caf%C3%A9.mkv"), "{value}");
        axum::http::HeaderValue::from_str(&value).expect("valid header value");
    }

    #[test]
    fn content_disposition_strips_header_hostile_ascii() {
        let value = content_disposition("attachment", "bad\"na\rme\\x.mkv");
        assert!(!value.contains('\r'));
        axum::http::HeaderValue::from_str(&value).expect("valid header value");
    }
}
