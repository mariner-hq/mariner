//! Route definitions for the Mariner API.
//!
//! All routes are mounted under `/api/v1` in the main router.
//!
//! # Sub-router convention
//!
//! Every resource module exposes its own `pub fn router -> Router<AppState>`
//! registering its full paths (identical to the `#[utoipa::path]` annotations,
//! so the served route and the documented route can never drift). This file
//! only composes them via [`Router::merge`] — adding a resource means adding a
//! module and one `.merge` line here, never a growing list of `.route`
//! calls.

pub mod catalog;
pub mod identity;
pub mod media;
pub mod ops;
pub mod social;
pub mod theme;

// Flat module aliases: resources are grouped into context directories, but the
// historical `routes::<name>::…` paths and the router composition below stay
// valid, so no call site changes with the regrouping.
pub use catalog::{
    browse, collections, enrichment, favorites, genres, home, images, items, libraries, markers,
    music, overrides, people, scan, search, shows, smart_playlists, technical_info,
};
pub use identity::{auth, devices, me, sessions, users};
pub use media::{downloads, hls, playback, serve, stream, subtitles, trickplay};
pub use ops::{
    activity_feed, admin, backups, events, jobs, metrics, scheduled_tasks, settings, system,
    webhooks,
};
pub use social::{party, share};

pub mod dto;
pub mod health;
pub mod openapi;
pub mod pagination;

#[cfg(test)]
mod parental_tests;

use axum::Router;

/// Build the versioned API sub-router (`/api/v1/...`).
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .merge(health::router())
        .merge(openapi::router())
        .merge(theme::router())
        .merge(home::router())
        .merge(browse::router())
        .merge(libraries::router())
        .merge(scan::router())
        .merge(items::router())
        .merge(genres::router())
        .merge(people::router())
        .merge(search::router())
        .merge(share::router())
        .merge(smart_playlists::router())
        .merge(stream::router())
        .merge(subtitles::router())
        .merge(collections::router())
        .merge(favorites::router())
        .merge(overrides::router())
        .merge(technical_info::router())
        .merge(markers::router())
        .merge(trickplay::router())
        .merge(shows::router())
        .merge(music::router())
        .merge(playback::router())
        .merge(party::router())
        .merge(enrichment::router())
        .merge(hls::router())
        .merge(images::router())
        .merge(downloads::router())
        .merge(auth::router())
        .merge(me::router())
        .merge(users::router())
        .merge(sessions::router())
        .merge(devices::router())
        .merge(settings::router())
        .merge(system::router())
        .merge(metrics::router())
        .merge(activity_feed::router())
        .merge(events::router())
        .merge(webhooks::router())
        .merge(admin::router())
        .merge(backups::router())
        .merge(scheduled_tasks::router())
        .merge(jobs::router())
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
