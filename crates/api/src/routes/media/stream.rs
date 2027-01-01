//! Direct-play, remux (Direct Stream), and transcode streaming endpoints.
//!
//! `GET /api/v1/items/:id/stream` serves media with HTTP `Range` support,
//! transcoding or remuxing (`-c copy` into a cached fMP4) only when the
//! client's target profile needs it. HEAD reports the content length and,
//! for remux, whether the job is still growing.

use crate::routes::content_disposition;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::Response;
use mariner_core::ItemId;
use mariner_core::events::{EventBus, StreamStarted};
use mariner_core::parental::ContentRestriction;
use mariner_core::services::{
    ByteRange, MediaServePlan, ParseRangeResult, PlaybackService, PlaybackSessionOptions,
    RemuxService, ServingRequest, StreamMetadata, StreamService, TranscodeProfile,
    TranscodeService,
};
use serde::Deserialize;
use std::path::Path as StdPath;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use crate::error::ApiError;
use crate::middleware::AuthUser;

/// Response header that tells the player's remux finalize poll a transcode
/// FALLBACK was served — protocol-identical to a growing remux (chunked 200,
/// `Accept-Ranges: none`), but never finalizing. The poll stops and re-enables
/// seeking on this signal instead of waiting forever.
pub(crate) const SERVE_MODE_HEADER: &str = "x-mariner-serve-mode";

/// Register the streaming routes under `/api/v1`.
pub fn router() -> Router<crate::AppState> {
    Router::new().route(
        "/api/v1/items/:id/stream",
        axum::routing::get(stream_item).head(stream_item),
    )
}

/// Optional transcode profile from query parameters.
#[derive(Debug, Deserialize, Default)]
pub struct TranscodeQuery {
    audio_index: Option<i64>,
    #[serde(default)]
    playback_sync: bool,
    container: Option<String>,
    video_codec: Option<String>,
    audio_codec: Option<String>,
    /// Remux-only: the playhead to anchor the remux at — the job fast-seeks
    /// there so playback starts at the resume/far-seek target. Ignored for
    /// direct play and transcode.
    start_seconds: Option<f64>,
    /// Explicit HDR/10-bit opt-in for direct `/stream` transcodes (default false).
    #[serde(default)]
    hdr: bool,
}

impl TranscodeQuery {
    fn into_profile(self) -> Option<TranscodeProfile> {
        let container = self.container?;
        if container.is_empty() {
            return None;
        }
        Some(TranscodeProfile {
            audio_index: self.audio_index,
            container,
            video_codec: self.video_codec.filter(|v| !v.is_empty()),
            audio_codec: self.audio_codec.filter(|v| !v.is_empty()),
        })
    }
}

/// Serve a media file — direct play, remux, or transcode based on client profile.
///
/// Supports HTTP `Range` (RFC 7233) for direct play and remux. Optional query
/// parameters (`container`, `video_codec`, `audio_codec`) trigger the
/// capability-decision layer.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/stream",
    params(
        ("id" = String, Path, description = "Media item ID"),
        ("playback_sync" = Option<bool>, Query, description = "After playback-sync transport_read_only discovery, send true on every GET including seeks and retries. Suppresses history writes, not authorization or stream events."),
        ("container" = Option<String>, Query, description = "Target container (e.g. mp4)"),
        ("video_codec" = Option<String>, Query, description = "Target video codec (e.g. h264)"),
        ("audio_codec" = Option<String>, Query, description = "Target audio codec (e.g. aac)"),
        ("audio_index" = Option<i64>, Query, description = "Absolute audio track_index from technical-info. Requires a target container and audio codec."),
        ("start_seconds" = Option<f64>, Query, description = "Remux only: the playhead to anchor the remux at (resume/far-seek). Omitted or 0 = from the start."),
        ("hdr" = Option<bool>, Query, description = "Explicit HDR/10-bit opt-in for transcodes (default false = SDR tone-mapped).")
    ),
    responses(
        (status = 200, description = "Full file served (direct play or remux)"),
        (status = 206, description = "Partial content (Range request)"),
        (status = 401, description = "Authentication required"),
        (status = 404, description = "Item not found or file missing"),
        (status = 416, description = "Range not satisfiable"),
        (status = 422, description = "Item restricted, audio index unavailable for this source revision, or target container or audio codec missing for audio selection", body = crate::error::ErrorBody),
        (status = 500, description = "Internal server error")
    ),
    tag = "streaming"
)]
// Axum calls this exact signature; a params struct would need manual
// `FromRequestParts` plumbing for no caller benefit.
#[allow(clippy::too_many_arguments)]
pub async fn stream_item(
    State(stream): State<StreamService>,
    State(transcode): State<TranscodeService>,
    State(remux): State<RemuxService>,
    State(playback): State<PlaybackService>,
    State(events): State<EventBus>,
    auth: AuthUser,
    Path(id): Path<String>,
    method: Method,
    headers: HeaderMap,
    Query(query): Query<TranscodeQuery>,
) -> Result<Response, ApiError> {
    let item_id = ItemId::parse_str(&id)?;
    let range_value = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );

    let mut meta: StreamMetadata = stream
        .resolve_metadata(
            item_id.clone(),
            restriction.as_ref(),
            Some((&auth.id(), auth.is_admin())),
        )
        .await?;

    if query.audio_index.is_some() {
        if query.container.as_deref().is_none_or(str::is_empty)
            || query.audio_codec.as_deref().is_none_or(str::is_empty)
        {
            return Err(ApiError::UnprocessableEntity(
                "audio_index requires container and audio_codec".into(),
            ));
        }
        StreamService::select_audio(
            &stream.pool(),
            &item_id,
            StdPath::new(&meta.file_path),
            &mut meta.tech_info,
            query.audio_index,
        )
        .await?;
    }

    // Maintain legacy session writes independently of successful transport events.
    if method == Method::GET && !query.playback_sync {
        playback
            .start_session(
                auth.id(),
                item_id.clone(),
                PlaybackSessionOptions {
                    position_seconds: query
                        .start_seconds
                        .filter(|s| s.is_finite() && *s >= 0.0)
                        .unwrap_or_default(),
                    duration_seconds: meta.duration_seconds,
                },
                auth.is_admin(),
                restriction.as_ref(),
            )
            .await?;
    }
    let delivery = query.delivery(false)?;
    let position_seconds = delivery.start_seconds;
    let get = method == Method::GET;
    let response = serve_media(
        &transcode,
        &remux,
        MediaRequest {
            item_id: &item_id,
            meta,
            range_value,
            method,
            delivery,
        },
    )
    .await?;
    if get
        && response.status().is_success()
        && stream
            .claim_start(auth.session_id.clone(), item_id.clone())
            .await
    {
        events
            .publish(&StreamStarted {
                user_id: auth.id(),
                item_id,
                position_seconds,
            })
            .await;
    }
    Ok(response)
}

pub(crate) struct MediaRequest<'a> {
    pub item_id: &'a ItemId,
    pub meta: StreamMetadata,
    pub range_value: Option<&'a str>,
    pub method: Method,
    pub delivery: DeliveryOptions<'a>,
}

pub(crate) struct DeliveryOptions<'a> {
    profile: Option<std::borrow::Cow<'a, TranscodeProfile>>,
    start_seconds: f64,
    hdr_requested: bool,
    native_only: bool,
    may_build: bool,
}

impl<'a> DeliveryOptions<'a> {
    pub(super) fn native(profile: &'a TranscodeProfile, start_seconds: f64) -> Self {
        Self {
            profile: Some(std::borrow::Cow::Borrowed(profile)),
            start_seconds,
            hdr_requested: false,
            native_only: true,
            may_build: true,
        }
    }
}

impl TranscodeQuery {
    pub(crate) fn delivery(self, guest: bool) -> Result<DeliveryOptions<'static>, ApiError> {
        if guest && self.audio_index.is_some() {
            return Err(ApiError::UnprocessableEntity(
                "guest audio selection unavailable".into(),
            ));
        }
        let hdr_requested = self.hdr;
        let start = StreamService::normalize_anchor(self.start_seconds);
        let profile = self.into_profile().map(std::borrow::Cow::Owned);
        if start.is_none() && profile.is_some() {
            return Err(ApiError::UnprocessableEntity(
                "start_seconds must be a non-negative number".into(),
            ));
        }
        Ok(DeliveryOptions {
            profile,
            start_seconds: start.unwrap_or_default(),
            hdr_requested,
            native_only: false,
            may_build: !guest,
        })
    }
}

/// Serve already-resolved media bytes — shared by the authenticated stream
/// route and the guest share stream route.
///
/// The decision (direct play / remux / transcode, growing vs complete, probe vs
/// build, failure fallbacks) lives in the core service; this function only maps
/// the returned [`MediaServePlan`] to HTTP — headers, Range responses, and body
/// streaming, the transport mechanics core deliberately leaves out.
///
/// The caller is responsible for authorizing access to `item_id` *before*
/// calling this: the authenticated route enforces parental restrictions via
/// `resolve_metadata`'s restriction, the guest route scope-checks the share
/// token first. No playback session or `StreamStarted` event is created here
/// — the authenticated route owns those (guests never create playback state).
pub(crate) async fn serve_media(
    transcode: &TranscodeService,
    remux: &RemuxService,
    request: MediaRequest<'_>,
) -> Result<Response, ApiError> {
    let MediaRequest {
        item_id,
        meta,
        range_value,
        method,
        delivery,
    } = request;
    let DeliveryOptions {
        profile,
        start_seconds,
        hdr_requested,
        native_only,
        may_build,
    } = delivery;
    let profile = profile.as_deref();
    let file_meta = match tokio::fs::metadata(&meta.file_path).await {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return not_found_response("file not found on disk");
        }
        Err(e) => {
            tracing::error!(path = %meta.file_path, error = %e, "failed to stat media file");
            return Err(ApiError::Internal(format!("failed to stat file: {e}")));
        }
    };
    let file_size = file_meta.len();
    // The remux cache key includes mtime, so an in-place edit cannot reuse a
    // stale remux.
    let mtime_secs = file_meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Unprobed or failed fetches fall back to direct play; the row is threaded
    // through `resolve_metadata` so it is fetched once per request.
    let tech_info = meta.tech_info.as_ref();

    let plan = StreamService::serving_plan(ServingRequest {
        item_id,
        meta: &meta,
        profile,
        tech_info,
        source_size: file_size,
        source_mtime_secs: mtime_secs,
        start_seconds,
        probe: method == Method::HEAD,
        may_build,
        remux,
    })
    .await?;

    match plan {
        MediaServePlan::Transcode { .. } if native_only => Err(ApiError::UnprocessableEntity(
            "native delivery unavailable; use authenticated HLS".into(),
        )),
        MediaServePlan::Direct => {
            let file = match tokio::fs::File::open(&meta.file_path).await {
                Ok(f) => f,
                Err(e) => {
                    tracing::error!(path = %meta.file_path, error = %e, "failed to open media file");
                    return Err(ApiError::Internal(format!("failed to open file: {e}")));
                }
            };
            let filename = StdPath::new(&meta.file_path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("stream");
            build_file_response(
                file,
                file_size,
                &meta.content_type,
                filename,
                range_value,
                method,
            )
            .await
        }
        MediaServePlan::RemuxComplete { path } => {
            // The decision only picks remux when a profile exists.
            let Some(profile) = profile else {
                return Err(ApiError::Internal(
                    "remux plan implies a profile (invariant broken)".into(),
                ));
            };
            let remux_size = match tokio::fs::metadata(&path).await {
                Ok(m) => m.len(),
                Err(e) => {
                    tracing::error!(path = %path.display(), error = %e, "failed to stat remuxed file");
                    return Err(ApiError::Internal(format!(
                        "failed to stat remuxed file: {e}"
                    )));
                }
            };
            let file = match tokio::fs::File::open(&path).await {
                Ok(f) => f,
                Err(e) => {
                    tracing::error!(path = %path.display(), error = %e, "failed to open remuxed file");
                    return Err(ApiError::Internal(format!(
                        "failed to open remuxed file: {e}"
                    )));
                }
            };
            let filename = remux_filename(&meta.file_path);
            build_file_response(
                file,
                remux_size,
                TranscodeService::content_type_for(profile),
                &filename,
                range_value,
                method,
            )
            .await
        }
        MediaServePlan::RemuxGrowing { handle } => {
            let Some(profile) = profile else {
                return Err(ApiError::Internal(
                    "remux plan implies a profile (invariant broken)".into(),
                ));
            };
            // A GET streams the growing file chunked; a HEAD sends headers only
            // (`Accept-Ranges: none`) so the player keeps polling. The decision
            // never spawns on a probe, so `handle` exists only for a real GET.
            let body = match (method, handle) {
                (Method::GET, Some(handle)) => Body::from_stream(handle.into_stream()),
                _ => Body::empty(),
            };
            let filename = remux_filename(&meta.file_path);
            Response::builder()
                .status(StatusCode::OK)
                .header(
                    header::CONTENT_TYPE,
                    TranscodeService::content_type_for(profile),
                )
                .header(header::ACCEPT_RANGES, "none")
                .header(
                    header::CONTENT_DISPOSITION,
                    content_disposition("inline", &filename),
                )
                .body(body)
                .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))
        }
        MediaServePlan::Transcode { profile } => {
            build_transcode_response(
                transcode,
                &meta,
                &profile,
                method,
                start_seconds,
                hdr_requested,
            )
            .await
        }
    }
}

/// Build the Range-aware response for an already-open file — the shared shape
/// of direct play and finalized-remux serving (200 / 206 / 416 per the Range
/// header). Pure HTTP mechanics.
async fn build_file_response(
    file: tokio::fs::File,
    file_size: u64,
    content_type: &str,
    filename: &str,
    range_value: Option<&str>,
    method: Method,
) -> Result<Response, ApiError> {
    match StreamService::parse_range(range_value, file_size) {
        ParseRangeResult::Full => {
            build_full_response(file, file_size, content_type, filename, method).await
        }
        ParseRangeResult::Partial(range) => {
            build_partial_response(file, range, file_size, content_type, filename, method).await
        }
        ParseRangeResult::Unsatisfiable => Ok(build_unsatisfiable_response(file_size)?),
    }
}

/// Content-Disposition name for a remuxed file: the source stem + `.mp4` (the
/// served bytes ARE mp4 — a stale extension would mislabel a "save as").
fn remux_filename(source_path: &str) -> String {
    StdPath::new(source_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("stream")
        .to_owned()
        + ".mp4"
}

/// Spawn ffmpeg and stream its stdout as the HTTP response body.
///
/// Returns 200 with chunked transfer encoding. No Content-Length (output
/// size is unknown). No Range support in v1. `start_seconds` fast-seeks the
/// input so an anchored session (remux fallback) resumes at the playhead
/// instead of from 0. The response carries
/// `X-Mariner-Serve-Mode: transcode` so the player's remux finalize poll can
/// tell a real transcode fallback from a still-growing remux.
async fn build_transcode_response(
    service: &TranscodeService,
    meta: &StreamMetadata,
    profile: &TranscodeProfile,
    method: Method,
    start_seconds: f64,
    hdr_requested: bool,
) -> Result<Response, ApiError> {
    let content_type = TranscodeService::content_type_for(profile);
    let filename = StdPath::new(&meta.file_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("stream");

    let (body, delivered_mode) = if method == Method::HEAD {
        (Body::empty(), None)
    } else {
        let input = StdPath::new(&meta.file_path);
        let lease = service
            .start_transcode_with_color(
                input,
                profile,
                start_seconds,
                meta.tech_info.as_ref().and_then(|t| t.audio_channels),
                meta.tech_info.as_ref(),
                hdr_requested,
            )
            .await?;
        let delivered_mode = lease.delivered_mode();
        let stream = lease.start_stream().await?;
        (Body::from_stream(stream), Some(delivered_mode))
    };

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "none")
        .header(SERVE_MODE_HEADER, "transcode")
        .header(
            header::CONTENT_DISPOSITION,
            content_disposition("inline", filename),
        );
    if let Some(mode) = delivered_mode {
        builder = builder.header("x-mariner-delivered-mode", mode);
    }
    let response = builder
        .body(body)
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?;

    Ok(response)
}

async fn build_full_response(
    file: tokio::fs::File,
    file_size: u64,
    content_type: &str,
    filename: &str,
    method: Method,
) -> Result<Response, ApiError> {
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        // 64 KiB chunks: the tokio-util default (8 KiB) would turn a 2 GB movie
        // into ~262k read syscalls instead of ~32k.
        let stream = ReaderStream::with_capacity(file, 64 * 1024);
        Body::from_stream(stream)
    };

    let response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, file_size.to_string())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_DISPOSITION,
            content_disposition("inline", filename),
        )
        .body(body)
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?;

    Ok(response)
}

async fn build_partial_response(
    mut file: tokio::fs::File,
    range: ByteRange,
    file_size: u64,
    content_type: &str,
    filename: &str,
    method: Method,
) -> Result<Response, ApiError> {
    let length = range.end - range.start + 1;

    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        file.seek(std::io::SeekFrom::Start(range.start))
            .await
            .map_err(|e| ApiError::Internal(format!("failed to seek file: {e}")))?;

        let limited = file.take(length);
        let stream = ReaderStream::with_capacity(limited, 64 * 1024);
        Body::from_stream(stream)
    };

    let response = Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, length.to_string())
        .header(
            header::CONTENT_RANGE,
            format!("bytes {}-{}/{}", range.start, range.end, file_size),
        )
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_DISPOSITION,
            content_disposition("inline", filename),
        )
        .body(body)
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?;

    Ok(response)
}

fn build_unsatisfiable_response(file_size: u64) -> Result<Response, ApiError> {
    Response::builder()
        .status(StatusCode::RANGE_NOT_SATISFIABLE)
        .header(header::CONTENT_RANGE, format!("bytes */{file_size}"))
        .body(Body::empty())
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))
}

fn not_found_response(message: &str) -> Result<Response, ApiError> {
    let body = serde_json::json!({
        "code": "not_found",
        "message": message,
    });
    let body = serde_json::to_vec(&body)
        .map_err(|e| ApiError::Internal(format!("failed to serialize 404 body: {e}")))?;
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))
}

#[cfg(test)]
mod tests {
    mod playback_grants;
    use super::*;
    use axum::http::Request;
    use axum::http::header::RANGE;
    use mariner_core::LibraryType;
    use mariner_core::NewMediaItem;
    use mariner_core::test_support;
    use tower::ServiceExt;

    async fn test_app() -> (
        axum::Router,
        ItemId,
        String,
        tempfile::TempDir,
        test_support::TestDb,
    ) {
        let db = test_support::test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");

        let lib = test_support::seed_library(&db.handle, "test-lib", LibraryType::Movie, "").await;

        let file_path = dir.path().join("test.mp4");
        let content: Vec<u8> = (0..1024u32).map(|i| (i % 256) as u8).collect();
        std::fs::write(&file_path, &content).expect("write test file");

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(1024)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build NewMediaItem");

        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = crate::create_router(state, Vec::new());

        (app, item.id, token, dir, db)
    }

    /// A fake transcoder script that copies the file after `-i` to stdout, so
    /// handler tests do not depend on real ffmpeg or valid media bytes while
    /// still exercising the startup-gated stream path.
    #[cfg(unix)]
    fn fake_transcode_service(media_dir: &std::path::Path) -> TranscodeService {
        use std::os::unix::fs::PermissionsExt;
        let script = media_dir.join("fake-transcoder.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nprev=''\nfor arg in \"$@\"; do\n  if [ \"$prev\" = '-i' ]; then cat \"$arg\"; exit 0; fi\n  prev=\"$arg\"\ndone\nexit 1\n",
        )
        .expect("write fake transcoder");
        let mut perms = std::fs::metadata(&script)
            .expect("script metadata")
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).expect("chmod fake transcoder");
        TranscodeService::new(std::sync::Arc::new(
            mariner_core::FfmpegRunner::with_executable(script.to_string_lossy().to_string()),
        ))
    }
    #[tokio::test]
    async fn full_file_200_with_content_length() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_LENGTH).unwrap(),
            "1024"
        );
    }

    #[tokio::test]
    async fn sync_ranges_never_move_an_anchor_even_after_new_progress_or_seek() {
        use crate::test_helpers::body_json;
        use serde_json::json;
        let (app, item, token, _dir, _db) = test_app().await;
        let range = async |query: &str| {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/v1/items/{item}/stream{query}"))
                        .header(RANGE, "bytes=0-15")
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        };
        let save = async |revision: i64, pos: i32| {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("PUT")
                        .uri(format!("/api/v1/items/{item}/playback-sync"))
                        .header("cookie", format!("mariner_session={token}"))
                        .header("content-type", "application/json")
                        .body(Body::from(
                            json!({"intent":"progress","base_revision":revision,
                    "mutation_id":mariner_core::PlaybackMutationId::new().to_string(),
                    "position_seconds":pos,"duration_seconds":100})
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            body_json(response).await
        };
        assert_eq!(save(0, 41).await["revision"], 1);
        range("?playback_sync=true").await;
        assert_eq!(save(1, 55).await["revision"], 2);
        range("?playback_sync=true&start_seconds=77").await;
        range("?playback_sync=true").await;
        let done = save(2, 98).await;
        assert_eq!(done["state"]["completed"], true);
        range("?playback_sync=true&start_seconds=31").await;
        let stale = save(2, 31).await;
        assert_eq!(stale["outcome"], "conflict");
        assert_eq!(stale["revision"], 3);
        assert_eq!(stale["state"]["position_seconds"], 98.0);
        range("").await;
        let legacy = save(3, 55).await;
        assert_eq!(legacy["revision"], 4);
        assert_eq!(legacy["state"]["position_seconds"], 0.0);
        assert_eq!(legacy["state"]["completed"], true);
    }

    #[tokio::test]
    async fn range_206_with_content_range() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=0-511")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    }

    #[tokio::test]
    async fn out_of_bounds_range_416() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=2000-")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    }

    #[tokio::test]
    async fn head_request_returns_headers_no_body() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_LENGTH).unwrap(),
            "1024"
        );
    }

    #[tokio::test]
    async fn missing_item_404() {
        let db = test_support::test_db().await;
        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = crate::create_router(state, Vec::new());
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000/stream")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn open_ended_range_206() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=512-")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    }

    #[tokio::test]
    async fn suffix_range_206() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header(RANGE, "bytes=-256")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    }

    #[tokio::test]
    async fn no_profile_direct_plays() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{item_id}/stream"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().get(header::CONTENT_LENGTH).is_some());
    }

    #[tokio::test]
    async fn compatible_profile_direct_plays() {
        let (app, item_id, token, _dir, _db) = test_app().await;
        // No probe data is seeded, so this exercises the direct-play fallback.
        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    /// A remux runner that copies the source file to the target (no ffmpeg
    /// needed) — the route-level stand-in for the real subprocess.
    #[derive(Debug, Default, Clone)]
    struct CopyRemuxRunner;

    #[async_trait::async_trait]
    impl mariner_core::services::RemuxRunner for CopyRemuxRunner {
        async fn remux(
            &self,
            input: &std::path::Path,
            output: &std::path::Path,
            _start_seconds: f64,
            _cancel: tokio_util::sync::CancellationToken,
        ) -> Result<(), mariner_core::services::RemuxRunError> {
            if let Some(parent) = output.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    mariner_core::services::RemuxRunError::SpawnError(e.to_string())
                })?;
            }
            std::fs::copy(input, output)
                .map(|_| ())
                .map_err(|e| mariner_core::services::RemuxRunError::SpawnError(e.to_string()))
        }
    }

    /// A remux runner that blocks until released (with a partial file on
    /// disk) — the deterministic growing-phase stand-in. `started` is a
    /// lossless channel (a Notify could be missed by a late awaiter); once
    /// the test receives it, the runner is guaranteed to be waiting on
    /// `release`, so the Notify ordering is safe.
    #[derive(Clone)]
    struct GatedRemuxRunner {
        started: tokio::sync::mpsc::Sender<()>,
        release: std::sync::Arc<tokio::sync::Notify>,
    }

    #[async_trait::async_trait]
    impl mariner_core::services::RemuxRunner for GatedRemuxRunner {
        async fn remux(
            &self,
            _input: &std::path::Path,
            output: &std::path::Path,
            _start_seconds: f64,
            _cancel: tokio_util::sync::CancellationToken,
        ) -> Result<(), mariner_core::services::RemuxRunError> {
            if let Some(parent) = output.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(output, b"growing-fmp4-bytes").expect("write partial");
            let _ = self.started.send(()).await;
            self.release.notified().await;
            Ok(())
        }
    }

    /// Seed an mkv item with h264/aac probe data and a state whose remux
    /// service uses the copy runner. Returns (state, item_id, token, remux_dir,
    /// media_dir).
    async fn remux_test_state(
        db: &test_support::TestDb,
        content: &[u8],
    ) -> (
        crate::AppState,
        ItemId,
        String,
        tempfile::TempDir,
        tempfile::TempDir,
    ) {
        remux_test_state_with_runner(db, content, std::sync::Arc::new(CopyRemuxRunner)).await
    }

    /// [`remux_test_state`] with an injected runner (the growing-phase and
    /// failure tests inject their own).
    async fn remux_test_state_with_runner(
        db: &test_support::TestDb,
        content: &[u8],
        runner: std::sync::Arc<dyn mariner_core::services::RemuxRunner>,
    ) -> (
        crate::AppState,
        ItemId,
        String,
        tempfile::TempDir,
        tempfile::TempDir,
    ) {
        let dir = tempfile::tempdir().expect("media tempdir");
        let remux_dir = tempfile::tempdir().expect("remux tempdir");
        let file_path = dir.path().join("movie.mkv");
        std::fs::write(&file_path, content).expect("write source file");

        let lib = test_support::seed_library(&db.handle, "remux-lib", LibraryType::Movie, "").await;
        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(content.len() as i64)
            .mtime(
                file_path
                    .metadata()
                    .unwrap()
                    .modified()
                    .unwrap()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs() as i64,
            )
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");
        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        // mkv container + browser-playable codecs → the remux candidate.
        let probe = mariner_core::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            audio_tracks: vec![
                mariner_core::ProbedAudioTrack {
                    track_index: 1,
                    codec: Some("aac".into()),
                    ..Default::default()
                },
                mariner_core::ProbedAudioTrack {
                    track_index: 4,
                    codec: Some("ac3".into()),
                    ..Default::default()
                },
                mariner_core::ProbedAudioTrack {
                    track_index: 7,
                    codec: Some("aac".into()),
                    ..Default::default()
                },
            ],
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(120.0),
            ..mariner_core::ProbedTechnicalInfo::default()
        };
        mariner_core::models::technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &probe,
        )
        .await
        .expect("store probe");

        let state = crate::AppState::new(db.pool.clone(), None)
            .with_write_actor_all(&db.handle)
            .with_remux(mariner_core::services::RemuxService::with_runner(
                runner,
                remux_dir.path().to_path_buf(),
                2,
                3600,
            ));
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        (state, item.id, token, remux_dir, dir)
    }

    #[tokio::test]
    async fn audio_selection_checks_item_membership_and_changes_the_serving_plan() {
        let db = test_support::test_db().await;
        let (state, item, token, _cache, _media) = remux_test_state(&db, &[0; 128]).await;
        let app = crate::create_router(state, Vec::new());
        for (index, status, mode) in [
            (0, 422, ""),
            (-1, 422, ""),
            (2, 422, ""),
            (1, 200, "remux"),
            (4, 200, "transcode"),
        ] {
            let response = app.clone().oneshot(Request::builder().method("HEAD")
                .uri(format!("/api/v1/items/{item}/stream?container=mp4&video_codec=h264&audio_codec=aac&audio_index={index}"))
                .header("cookie", format!("mariner_session={token}"))
                .body(Body::empty()).unwrap()).await.unwrap();
            assert_eq!(response.status().as_u16(), status);
            if status == 200 {
                assert_eq!(
                    response.headers().contains_key(SERVE_MODE_HEADER),
                    mode == "transcode"
                );
                assert_eq!(response.headers()[header::ACCEPT_RANGES], "none");
            }
        }
    }

    #[tokio::test]
    async fn remuxable_profile_serves_remuxed_mp4_with_range() {
        let db = test_support::test_db().await;
        let content: Vec<u8> = (0..2048u32).map(|i| (i % 256) as u8).collect();
        let (state, item_id, token, _remux_dir, dir) = remux_test_state(&db, &content).await;

        // Pre-seed a finalized cache entry; the route keys off the real file
        // mtime, which `serve_media` stats from disk.
        let remux = state.remux_service.clone();
        let mtime = std::fs::metadata(dir.path().join("movie.mkv"))
            .expect("source meta")
            .modified()
            .expect("source mtime")
            .duration_since(std::time::UNIX_EPOCH)
            .expect("epoch")
            .as_secs() as i64;
        let target = remux.remux_path(&item_id, content.len() as u64, mtime, 0.0);
        std::fs::create_dir_all(target.parent().expect("parent")).expect("cache dir");
        std::fs::write(&target, &content).expect("seed remuxed file");
        std::fs::write(
            mariner_core::services::RemuxService::done_marker_for(&target),
            b"",
        )
        .expect("seed marker");

        let app = crate::create_router(state, Vec::new());

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4"
        );
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_LENGTH)
                .unwrap()
                .to_str()
                .unwrap(),
            content.len().to_string()
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "bytes"
        );

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header(RANGE, "bytes=100-199")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_RANGE)
                .unwrap()
                .to_str()
                .unwrap(),
            format!("bytes 100-199/{}", content.len())
        );
    }

    #[tokio::test]
    async fn remux_head_probe_does_not_build_the_cache() {
        let db = test_support::test_db().await;
        let (state, item_id, token, remux_dir, _dir) = remux_test_state(&db, &[0u8; 1024]).await;
        let app = crate::create_router(state, Vec::new());

        // HEAD is the player's finalize poll — it must NOT spawn a remux.
        let response = app
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4"
        );
        // Nothing cached: no byte ranges until the job finalizes. Axum still
        // emits `Content-Length: 0` for the empty probe body, which is why the
        // player keys on `Accept-Ranges` rather than length.
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "none"
        );
        assert!(
            std::fs::read_dir(remux_dir.path())
                .expect("remux dir")
                .next()
                .is_none(),
            "HEAD must not create the remux cache"
        );
    }

    #[tokio::test]
    async fn growing_remux_streams_the_partial_until_finalized() {
        let db = test_support::test_db().await;
        let (started_tx, mut started_rx) = tokio::sync::mpsc::channel(8);
        let release = std::sync::Arc::new(tokio::sync::Notify::new());
        let runner = std::sync::Arc::new(GatedRemuxRunner {
            started: started_tx,
            release: release.clone(),
        });
        let content = b"growing-fmp4-bytes";
        let (state, item_id, token, remux_dir, _dir) =
            remux_test_state_with_runner(&db, content, runner).await;
        let app = crate::create_router(state, Vec::new());

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4"
        );
        assert!(
            response.headers().get(header::CONTENT_LENGTH).is_none(),
            "growing GET must not report a Content-Length"
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "none"
        );

        // The job has written its partial and is blocked; release it, then the
        // body streams the partial to the end.
        started_rx.recv().await.expect("job started");
        release.notify_waiters();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        assert_eq!(&body[..], content);

        let response = app
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri(format!(
                        "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_LENGTH)
                .unwrap()
                .to_str()
                .unwrap(),
            content.len().to_string()
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "bytes"
        );
        assert!(
            std::fs::read_dir(remux_dir.path())
                .expect("remux dir")
                .next()
                .is_some(),
            "the job built the cache"
        );
    }

    #[tokio::test]
    async fn start_seconds_anchors_the_remux_cache_key() {
        let db = test_support::test_db().await;
        let content: Vec<u8> = (0..1024u32).map(|i| (i % 256) as u8).collect();
        let (state, item_id, token, _remux_dir, dir) = remux_test_state(&db, &content).await;
        let remux = state.remux_service.clone();

        let mtime = std::fs::metadata(dir.path().join("movie.mkv"))
            .expect("source meta")
            .modified()
            .expect("source mtime")
            .duration_since(std::time::UNIX_EPOCH)
            .expect("epoch")
            .as_secs() as i64;
        let anchored = remux.remux_path(&item_id, content.len() as u64, mtime, 42.0);
        std::fs::create_dir_all(anchored.parent().expect("parent")).expect("cache dir");
        std::fs::write(&anchored, &content).expect("seed anchored file");
        std::fs::write(
            mariner_core::services::RemuxService::done_marker_for(&anchored),
            b"",
        )
        .expect("seed marker");

        let app = crate::create_router(state, Vec::new());
        let uri = |anchor: &str| {
            format!(
                "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac&start_seconds={anchor}"
            )
        };

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri("42"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_LENGTH)
                .unwrap()
                .to_str()
                .unwrap(),
            content.len().to_string(),
            "the anchored cache hit serves the seeded file"
        );

        // Without an anchor this is a different cache key, so it grows instead
        // of reusing the anchored file.
        let response = app
            .oneshot(
                Request::builder()
                    .uri(uri("0"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            response.headers().get(header::CONTENT_LENGTH).is_none(),
            "anchor 0 is a different key — must grow"
        );

        let mut spins = 0;
        loop {
            if remux
                .is_complete(&remux.remux_path(&item_id, content.len() as u64, mtime, 0.0))
                .await
            {
                break;
            }
            assert!(spins < 10_000, "zero-anchor job never completed");
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            spins += 1;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn remux_failure_falls_back_to_transcode() {
        let db = test_support::test_db().await;
        #[derive(Debug, Default, Clone)]
        struct FailingRemuxRunner {
            calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        }
        #[async_trait::async_trait]
        impl mariner_core::services::RemuxRunner for FailingRemuxRunner {
            async fn remux(
                &self,
                _input: &std::path::Path,
                _output: &std::path::Path,
                _start_seconds: f64,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> Result<(), mariner_core::services::RemuxRunError> {
                self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Err(mariner_core::services::RemuxRunError::RemuxFailed {
                    status: "exit status: 1".into(),
                    stderr: "boom".into(),
                })
            }
        }
        let runner = std::sync::Arc::new(FailingRemuxRunner {
            calls: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        });
        let (mut state, item_id, token, _remux_dir, dir) =
            remux_test_state_with_runner(&db, b"fake mkv", runner.clone()).await;
        state.transcode_service = fake_transcode_service(dir.path());
        let remux = state.remux_service.clone();
        let app = crate::create_router(state, Vec::new());
        let uri = format!(
            "/api/v1/items/{item_id}/stream?container=mp4&video_codec=h264&audio_codec=aac"
        );
        let cookie = format!("mariner_session={token}");
        let mtime = std::fs::metadata(dir.path().join("movie.mkv"))
            .expect("source meta")
            .modified()
            .expect("source mtime")
            .duration_since(std::time::UNIX_EPOCH)
            .expect("epoch")
            .as_secs() as i64;
        let target = remux.remux_path(&item_id, b"fake mkv".len() as u64, mtime, 0.0);

        // The job is spawned and the growing stream serves the (never-produced)
        // partial, which is still a playable 200.
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&uri)
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4"
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "none"
        );

        // The failed job leaves a tombstone, so the next request degrades to the
        // direct transcode stream instead of spawning another doomed job.
        let mut spins = 0;
        loop {
            if remux.is_failed(&target).await {
                break;
            }
            assert!(spins < 10_000, "failure tombstone never appeared");
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            spins += 1;
        }
        let response = app
            .oneshot(
                Request::builder()
                    .uri(&uri)
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/mp4"
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "none"
        );
        assert_eq!(
            runner.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the fallback must not re-spawn the failed remux"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn incompatible_profile_transcodes() {
        let db = test_support::test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");

        let lib =
            test_support::seed_library(&db.handle, "transcode-lib", LibraryType::Movie, "").await;

        let file_path = dir.path().join("test.mkv");
        std::fs::write(&file_path, b"fake media content for transcode test").expect("write file");

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(37)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");

        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        let probe = mariner_core::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(120.0),
            ..mariner_core::ProbedTechnicalInfo::default()
        };
        mariner_core::models::technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &probe,
        )
        .await
        .expect("store probe");

        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        state.transcode_service = fake_transcode_service(dir.path());
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = crate::create_router(state, Vec::new());

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{}/stream?container=webm&video_codec=av1&audio_codec=opus",
                        item.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "video/webm"
        );
        assert_eq!(
            response.headers().get(header::ACCEPT_RANGES).unwrap(),
            "none"
        );
        assert!(response.headers().get(header::CONTENT_LENGTH).is_none());
    }

    #[tokio::test]
    async fn vp8_and_vp9_transcodes_return_422() {
        // No software libvpx and no hardware VP8/VP9 mapping: reject with 422,
        // not a spawn 500.
        let db = test_support::test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let lib =
            test_support::seed_library(&db.handle, "vp9-reject-lib", LibraryType::Movie, "").await;

        let file_path = dir.path().join("test.mkv");
        std::fs::write(&file_path, b"fake media content").expect("write file");

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(37)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");
        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        let probe = mariner_core::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(120.0),
            ..mariner_core::ProbedTechnicalInfo::default()
        };
        mariner_core::models::technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &probe,
        )
        .await
        .expect("store probe");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = crate::create_router(state, Vec::new());

        for codec in ["vp9", "vp8"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!(
                            "/api/v1/items/{}/stream?container=webm&video_codec={codec}&audio_codec=opus",
                            item.id
                        ))
                        .header("cookie", format!("mariner_session={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();

            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{codec} is unsupported by this artifact and must be a 422, not a 500"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn transcode_creates_playback_session() {
        let db = test_support::test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let file_path = dir.path().join("session_transcode.mkv");
        std::fs::write(&file_path, b"session transcode content").expect("write file");

        let lib = test_support::seed_library(&db.handle, "ts-lib", LibraryType::Movie, "").await;

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(23)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");

        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        let probe = mariner_core::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(120.0),
            ..mariner_core::ProbedTechnicalInfo::default()
        };
        mariner_core::models::technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &probe,
        )
        .await
        .expect("store probe");

        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        state.transcode_service = fake_transcode_service(dir.path());
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id.clone())
            .await
            .expect("create session");
        let app = crate::create_router(state, Vec::new());

        let response = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/api/v1/items/{}/stream?container=webm&video_codec=av1&audio_codec=opus",
                        item.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let state_row =
            mariner_core::models::playback_state::find_by_user_and_item(&db.pool, user.id, item.id)
                .await
                .expect("find playback state")
                .expect("playback state should exist");

        assert_eq!(state_row.position_seconds, 0.0);
        assert!(!state_row.completed);
    }

    #[tokio::test]
    async fn transcode_head_returns_headers_no_body() {
        let db = test_support::test_db().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let file_path = dir.path().join("head_transcode.mkv");
        std::fs::write(&file_path, b"head transcode test").expect("write file");

        let lib = test_support::seed_library(&db.handle, "ht-lib", LibraryType::Movie, "").await;

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(file_path.to_string_lossy().to_string())
            .size(17)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build item");

        let item = mariner_core::models::media_item::insert(&db.handle, &item)
            .await
            .expect("insert item");

        let probe = mariner_core::ProbedTechnicalInfo {
            container: Some("matroska,webm".into()),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
            resolution_width: None,
            resolution_height: None,
            duration_seconds: Some(60.0),
            ..mariner_core::ProbedTechnicalInfo::default()
        };
        mariner_core::models::technical_info::store_probe_result(
            &db.pool,
            &db.handle,
            item.id.clone(),
            &probe,
        )
        .await
        .expect("store probe");

        let state = crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
        let app = crate::create_router(state, Vec::new());

        let response = app
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri(format!(
                        "/api/v1/items/{}/stream?container=webm&video_codec=av1&audio_codec=opus",
                        item.id
                    ))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().get(header::CONTENT_TYPE).is_some());
        // The serve-mode header tells the player's remux finalize poll this is a
        // transcode fallback (never finalizing), so it stops polling and
        // re-enables seeking.
        assert_eq!(
            response
                .headers()
                .get(SERVE_MODE_HEADER)
                .map(|v| v.to_str().unwrap_or("")),
            Some("transcode")
        );
    }
}
