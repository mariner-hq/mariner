//! Streaming service — the media-serving decision layer.
//!
//! One business capability: decide how to serve a media file — direct play,
//! remux (Direct Stream), or transcode — plus the supporting metadata work:
//! item lookup, missing-file guard, content-type resolution, and Range-header
//! parsing. The decision is the service's; file I/O and HTTP response
//! construction stay in the API handler.
//!
//! # Content-type resolution order
//!
//! 1. **File extension** (most precise — disambiguates multi-format containers
//!    like `"mov,mp4,m4a,3gp,3g2,mj2"` reported by ffprobe).
//! 2. **Probe container** tokens from ffprobe's `format.format_name`
//!    (comma-separated fallback).
//! 3. **`application/octet-stream`** (last resort).

use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use crate::services::remux::{GrowingRemux, RemuxService, RemuxTarget};
use crate::services::transcode::{TranscodeProfile, TranscodeService};
use crate::{ItemId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::technical_info;
use mariner_db::models::{MediaItem, media_item};
use std::path::{Path, PathBuf};
use thiserror::Error;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Resolved metadata for a stream request — the handler opens the file from this.
#[derive(Debug, Clone)]
pub struct StreamMetadata {
    /// Absolute path to the media file on disk (from `media_item.path`).
    pub file_path: String,
    /// Resolved MIME type (extension-first, probe-fallback, octet-stream last).
    pub content_type: String,
    /// Duration in seconds from probed technical info, or `0.0` if not probed yet.
    pub duration_seconds: f64,
    /// The probed technical-info summary, when present. Threaded through from
    /// [`StreamService::resolve_metadata`] so the serving decision doesn't
    /// re-fetch the same row it just loaded (sonic finding: one indexed read
    /// per stream request).
    pub tech_info: Option<mariner_db::models::technical_info::MediaTechnicalInfo>,
}

/// A parsed byte range — `start` and `end` are both inclusive and 0-indexed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    /// Inclusive end byte position (clamped to `file_size - 1`).
    pub end: u64,
}

/// Outcome of parsing an HTTP `Range` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseRangeResult {
    /// No `Range` header — serve the full file (200).
    Full,
    /// A valid byte range — serve partial content (206).
    Partial(ByteRange),
    /// The range is syntactically valid but cannot be satisfied (e.g.
    /// `start >= file_size` or the file is empty). Return 416.
    Unsatisfiable,
}

/// The resolved way to serve a media item — the handler maps this to an HTTP
/// response. Deciding WHICH path (and the fallbacks) is the service's job
///  only the transport mechanics — headers, Range responses, body
/// streaming — belong to the handler.
#[derive(Debug)]
pub enum MediaServePlan {
    /// Serve the source file itself (direct play) — Range-able.
    Direct,
    /// Serve the finalized remuxed fMP4 through Range (Direct Stream, WI-5).
    RemuxComplete {
        /// The cached fMP4 path.
        path: PathBuf,
    },
    /// The remux is not ready yet (Direct Stream, WI-5 v2). `handle` is
    /// `Some` when a job is running — the handler streams the growing file
    /// (chunked, no Range); `None` is the probe (HEAD) answer for a target
    /// that isn't built — the handler sends header-only 200 with
    /// `Accept-Ranges: none`. The probe never spawns a job.
    RemuxGrowing {
        /// The running job's stream handle; `None` on a probe for an unbuilt
        /// target (nothing is running — the handler emits headers only).
        handle: Option<GrowingRemux>,
    },
    /// Stream a transcode of the source targeting the profile.
    Transcode {
        /// The target profile (container + codecs) the transcode produces.
        profile: TranscodeProfile,
    },
}

/// Inputs to the serving decision — one cohesive domain concept:
/// everything the decision layer needs to pick direct / remux / transcode.
pub struct ServingRequest<'a> {
    /// The item being streamed (the remux cache key's item component).
    pub item_id: &'a ItemId,
    /// The resolved item metadata (source path, content type, duration).
    pub meta: &'a StreamMetadata,
    /// The client's requested target profile; `None` = direct play.
    pub profile: Option<&'a TranscodeProfile>,
    /// The probed source technical info; `None` when unprobed or the probe
    /// fetch failed (direct play is then the safe default).
    pub tech_info: Option<&'a technical_info::MediaTechnicalInfo>,
    /// The source file's size (the remux cache key's identity component).
    pub source_size: u64,
    /// The source file's mtime in seconds (the remux cache key's identity
    /// component).
    pub source_mtime_secs: i64,
    /// Remux-only anchor (WI-5 v2): the playhead the job fast-seeks to.
    pub start_seconds: f64,
    /// True for HEAD — the plan must NOT build (spawn) anything; it reports
    /// the current state so the handler can emit accurate headers.
    pub probe: bool,
    /// Whether this request may SPAWN a remux job. False on the guest
    /// share-token path: guests may consume an existing cache entry (complete
    /// or already growing) but never build one — an attacker holding a share
    /// link must not be able to mint anchor-keyed cache files / spawn `-c
    /// copy` ffmpeg jobs (forty-five-fc High).
    pub may_build: bool,
    /// The remux service the decision resolves the remux state through.
    pub remux: &'a RemuxService,
}

/// Errors specific to the streaming capability.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StreamError {
    /// The item does not exist in the database.
    #[error("media item not found: {0}")]
    ItemNotFound(String),

    /// The scanner has marked the file as missing from disk (`missing_since` is set).
    #[error("file is marked missing (scanner removed it): {0}")]
    FileMissing(String),

    /// A database-level error occurred.
    #[error("database error: {0}")]
    DatabaseError(String),
}

impl From<ModelError> for StreamError {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::MediaItemNotFound(id) => StreamError::ItemNotFound(id),
            other => StreamError::DatabaseError(other.to_string()),
        }
    }
}

// ---------------------------------------------------------------------------
// StreamService
// ---------------------------------------------------------------------------

/// Direct-play streaming capability.
///
/// Resolves item metadata from the database, maps container/extension to MIME
/// types, and parses HTTP Range headers. File I/O stays in the API handler so
/// the service can be tested without real files on disk.
#[derive(Clone)]
pub struct StreamService {
    pool: sqlx::SqlitePool,
}

impl StreamService {
    /// Create a streaming service backed by the given pool.
    pub fn new(pool: sqlx::SqlitePool) -> Self {
        Self { pool }
    }

    /// Access the underlying pool for callers that need a direct handle
    /// (e.g. the HLS route passing it to `HlsService::start_session`).
    pub fn pool(&self) -> sqlx::SqlitePool {
        self.pool.clone()
    }

    /// Fetch the probed technical-info summary for an item, or `None` if the
    /// item has not been probed yet.
    ///
    /// Exposed here so the API crate's transcode decision layer reaches the
    /// repository through a service — the repo module is crate-internal in
    /// production builds.
    pub async fn technical_info(
        &self,
        item_id: ItemId,
    ) -> Result<Option<technical_info::MediaTechnicalInfo>, ModelError> {
        technical_info::find_optional_by_media_item_id(&self.pool, item_id).await
    }

    /// Resolve the metadata needed to serve a media file over HTTP.
    ///
    /// Returns an error if the item is not found, is marked missing, or if
    /// a database error occurs. The returned [`StreamMetadata`] is used by
    /// the handler to open the file and construct the HTTP response.
    /// `restriction` reports restricted items as not found.
    /// `viewer`/`is_admin` enforce the grants model: an ungranted
    /// standard user gets the same 404 as a missing item. `viewer` is `None`
    /// for guest share-token flows, which are authorized by their token scope
    /// instead.
    pub async fn resolve_metadata(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<StreamMetadata, StreamError> {
        let item: MediaItem = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer {
            let allowed =
                access::can_access_library(&self.pool, is_admin, viewer, &item.library_id)
                    .await
                    .map_err(|e| StreamError::DatabaseError(e.to_string()))?;
            if !allowed {
                return Err(StreamError::ItemNotFound(item_id.to_string()));
            }
        }
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;

        // Reject items the scanner has already marked as gone.
        if item.missing_since.is_some() {
            return Err(StreamError::FileMissing(item_id.to_string()));
        }

        let tech_info = technical_info::find_optional_by_media_item_id(&self.pool, item_id)
            .await
            .map_err(|e| StreamError::DatabaseError(e.to_string()))?;

        let container = tech_info.as_ref().and_then(|t| t.container.as_deref());
        let content_type = resolve_content_type(container, &item.path);
        let duration_seconds = tech_info
            .as_ref()
            .and_then(|t| t.duration_seconds)
            .unwrap_or(0.0);

        Ok(StreamMetadata {
            file_path: item.path,
            content_type,
            duration_seconds,
            tech_info,
        })
    }

    /// Decide how to serve a media item: direct play, remux (Direct Stream),
    /// or transcode — the three-way decision layer (: the decision is
    /// the service's; the handler only maps the returned plan to an HTTP
    /// response).
    ///
    /// The fallbacks are deliberate non-errors, preserved from the decision's
    /// history: no probe data → direct play (the safe default); a remux that
    /// fails at runtime (transcoder missing, unmuxable stream) → transcode so
    /// the request still produces playable bytes. `probe` (HEAD) never builds:
    /// an unbuilt remux target resolves to `RemuxGrowing { handle: None }`
    /// without spawning the job.
    pub async fn serving_plan(req: ServingRequest<'_>) -> MediaServePlan {
        let Some(profile) = req.profile else {
            return MediaServePlan::Direct;
        };

        if TranscodeService::can_direct_play(req.tech_info, profile) {
            return MediaServePlan::Direct;
        }

        if !TranscodeService::can_remux(req.tech_info, profile) {
            return MediaServePlan::Transcode {
                profile: profile.clone(),
            };
        }

        // Remux path (Direct Stream). The cache key encodes the source
        // identity AND the anchor (WI-5 v2) — a resume at 42 s and a full
        // play are distinct entries.
        let target = req.remux.remux_path(
            req.item_id,
            req.source_size,
            req.source_mtime_secs,
            req.start_seconds,
        );

        // A previous attempt failed (`.failed` tombstone) — don't spawn a
        // doomed job on every request; degrade to the transcode stream (the
        // player stays on the same src and still gets playable bytes).
        if req.remux.is_failed(&target).await {
            tracing::warn!(
                item_id = %req.item_id,
                target = %target.display(),
                "remux previously failed; falling back to transcode"
            );
            return MediaServePlan::Transcode {
                profile: profile.clone(),
            };
        }

        // Guests (share-token flows) may consume the remux cache but never
        // build it: spawning `-c copy` jobs per attacker-chosen anchor would
        // turn a share link into a disk-fill + ffmpeg-churn primitive
        // (forty-five-fc High). They get the completed file, share a job a
        // privileged user already started, or fall back to transcode — the
        // same answer a probe gets, so the client's finalize poll (HEAD)
        // never waits on a job that won't start.
        if !req.may_build {
            if req.remux.is_complete(&target).await {
                return MediaServePlan::RemuxComplete { path: target };
            }
            if let Some(handle) = req.remux.in_flight_handle(&target).await {
                return MediaServePlan::RemuxGrowing {
                    handle: Some(handle),
                };
            }
            return MediaServePlan::Transcode {
                profile: profile.clone(),
            };
        }

        if req.probe {
            // Report the current state without building anything.
            return if req.remux.is_complete(&target).await {
                MediaServePlan::RemuxComplete { path: target }
            } else {
                MediaServePlan::RemuxGrowing { handle: None }
            };
        }

        match req
            .remux
            .ensure_remuxed(
                req.item_id,
                Path::new(&req.meta.file_path),
                req.source_size,
                req.source_mtime_secs,
                req.start_seconds,
            )
            .await
        {
            Ok(RemuxTarget::Complete { path }) => MediaServePlan::RemuxComplete { path },
            Ok(RemuxTarget::Growing { handle }) => MediaServePlan::RemuxGrowing {
                handle: Some(handle),
            },
            Err(e) => {
                tracing::warn!(
                    item_id = %req.item_id,
                    error = %e,
                    "remux failed; falling back to transcode"
                );
                MediaServePlan::Transcode {
                    profile: profile.clone(),
                }
            }
        }
    }

    /// Parse an HTTP `Range` header value into a [`ParseRangeResult`].
    ///
    /// `file_size` is the actual on-disk size (from `tokio::fs::metadata`),
    /// not the stale DB value. For a zero-byte file, any range request is
    /// automatically unsatisfiable.
    ///
    /// This is a pure function — no I/O or database access.
    pub fn parse_range(header: Option<&str>, file_size: u64) -> ParseRangeResult {
        let header = match header {
            Some(h) => h.trim(),
            None => return ParseRangeResult::Full,
        };

        // Strip the "bytes=" prefix (case-insensitive), with optional
        // whitespace between "bytes" and "=" (RFC 7233 §2.1) — no allocation.
        let after_prefix = if header
            .get(..5)
            .is_some_and(|pre| pre.eq_ignore_ascii_case("bytes"))
        {
            header[5..].trim_start()
        } else {
            header.trim()
        };
        let ranges_str = match after_prefix.strip_prefix('=') {
            Some(rest) => rest.trim(),
            None => return ParseRangeResult::Unsatisfiable,
        };

        // Multiple ranges: take only the first one (v1 scope).
        let first_range = match ranges_str.split(',').next() {
            Some(r) => r.trim(),
            None => return ParseRangeResult::Unsatisfiable,
        };

        // An empty file cannot satisfy any range request.
        if file_size == 0 {
            return ParseRangeResult::Unsatisfiable;
        }

        // Suffix range: `bytes=-N` — last N bytes.
        if let Some(suffix) = first_range.strip_prefix('-') {
            return parse_suffix_range(suffix, file_size);
        }

        // Split on the first '-' to get start and optional end.
        let (start_str, end_str) = match first_range.split_once('-') {
            Some((s, e)) => (s.trim(), e.trim()),
            None => return ParseRangeResult::Unsatisfiable,
        };

        let start: u64 = match start_str.parse() {
            Ok(v) => v,
            Err(_) => return ParseRangeResult::Unsatisfiable,
        };

        // `bytes=N-` — open-ended, from N to end of file.
        if end_str.is_empty() {
            return parse_open_ended_range(start, file_size);
        }

        // `bytes=N-M` — closed range.
        let end: u64 = match end_str.parse() {
            Ok(v) => v,
            Err(_) => return ParseRangeResult::Unsatisfiable,
        };

        parse_closed_range(start, end, file_size)
    }
}

// ---------------------------------------------------------------------------
// Range parsing helpers
// ---------------------------------------------------------------------------

/// Parse `bytes=-N` — suffix range (last N bytes).
fn parse_suffix_range(suffix: &str, file_size: u64) -> ParseRangeResult {
    let count: u64 = match suffix.trim().parse() {
        Ok(v) => v,
        Err(_) => return ParseRangeResult::Unsatisfiable,
    };

    if count == 0 {
        return ParseRangeResult::Unsatisfiable;
    }

    // Clamp suffix start so we don't underflow.
    let start = file_size.saturating_sub(count);
    let end = file_size - 1;

    ParseRangeResult::Partial(ByteRange { start, end })
}

/// Parse `bytes=N-` — open-ended, from N to end of file.
fn parse_open_ended_range(start: u64, file_size: u64) -> ParseRangeResult {
    if start >= file_size {
        return ParseRangeResult::Unsatisfiable;
    }

    let end = file_size - 1;
    ParseRangeResult::Partial(ByteRange { start, end })
}

/// Parse `bytes=N-M` — closed range.
fn parse_closed_range(start: u64, end: u64, file_size: u64) -> ParseRangeResult {
    // Clamp end to the last valid byte position.
    let end = end.min(file_size - 1);

    // If start is already past the clamped end, the range cannot be satisfied.
    if start > end {
        return ParseRangeResult::Unsatisfiable;
    }

    ParseRangeResult::Partial(ByteRange { start, end })
}

// ---------------------------------------------------------------------------
// Content-type resolution
// ---------------------------------------------------------------------------

/// Map a file extension (without the dot) to its MIME type.
///
/// Case-insensitive (extensions arrive from the filesystem in mixed case); no
/// allocation — compares with `eq_ignore_ascii_case` over a static table.
/// Mirrors the scanner's hardcoded extension lists for exhaustive coverage.
fn mime_from_extension(ext: &str) -> Option<&'static str> {
    const TABLE: &[(&str, &str)] = &[
        // Video
        ("mp4", "video/mp4"),
        ("m4v", "video/mp4"),
        ("mkv", "video/x-matroska"),
        ("avi", "video/x-msvideo"),
        ("mov", "video/quicktime"),
        ("wmv", "video/x-ms-asf"),
        ("flv", "video/x-flv"),
        ("webm", "video/webm"),
        ("mpg", "video/mpeg"),
        ("mpeg", "video/mpeg"),
        ("ts", "video/mp2t"),
        ("m2ts", "video/mp2t"),
        ("iso", "application/x-iso9660-image"),
        ("ogv", "video/ogg"),
        // Audio
        ("mp3", "audio/mpeg"),
        ("flac", "audio/flac"),
        ("wav", "audio/wav"),
        ("aac", "audio/aac"),
        ("ogg", "audio/ogg"),
        ("wma", "audio/x-ms-wma"),
        ("m4a", "audio/mp4"),
        ("opus", "audio/opus"),
        ("aiff", "audio/aiff"),
        ("dsf", "audio/dsf"),
        ("dff", "audio/dff"),
    ];
    TABLE
        .iter()
        .find(|(key, _)| ext.eq_ignore_ascii_case(key))
        .map(|(_, mime)| *mime)
}

/// Map an ffprobe `format.format_name` token to its MIME type.
fn mime_from_container_token(token: &str) -> Option<&'static str> {
    match token {
        "matroska" => Some("video/x-matroska"),
        "webm" => Some("video/webm"),
        "mov" => Some("video/quicktime"),
        "mp4" => Some("video/mp4"),
        "m4a" => Some("audio/mp4"),
        "avi" => Some("video/x-msvideo"),
        "asf" | "wmv" => Some("video/x-ms-asf"),
        "flv" => Some("video/x-flv"),
        "ogg" => Some("video/ogg"),
        "wav" => Some("audio/wav"),
        "mp3" => Some("audio/mpeg"),
        "aac" => Some("audio/aac"),
        "flac" => Some("audio/flac"),
        "opus" => Some("audio/opus"),
        "mpegts" => Some("video/mp2t"),
        _ => None,
    }
}

/// Full content-type resolution following the priority chain.
fn resolve_content_type(probe_container: Option<&str>, file_path: &str) -> String {
    // 1. Extension-based (most precise — disambiguates multi-format containers).
    let ext = Path::new(file_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");

    if let Some(mime) = mime_from_extension(ext) {
        return mime.to_owned();
    }

    // 2. Probe container fallback — split comma-separated tokens, first match wins.
    if let Some(container) = probe_container {
        for token in container.split(',') {
            let token = token.trim();
            if let Some(mime) = mime_from_container_token(token) {
                return mime.to_owned();
            }
        }
    }

    // 3. Last resort.
    "application/octet-stream".to_owned()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ItemId;
    use crate::test_support;
    use mariner_db::models::LibraryType;
    use mariner_db::models::media_item::NewMediaItem;

    // ------------------------------------------------------------------
    // resolve_metadata
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn resolve_metadata_returns_metadata_for_valid_item() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let item = seed_movie_item(&db.handle, "/media/movies/test.mp4", 1024).await;

        let service = StreamService::new(pool);
        let meta = service
            .resolve_metadata(item.id, None, None)
            .await
            .expect("resolve_metadata should succeed");

        assert_eq!(meta.file_path, "/media/movies/test.mp4");
        assert_eq!(meta.content_type, "video/mp4");
        assert_eq!(meta.duration_seconds, 0.0); // No probe data
    }

    #[tokio::test]
    async fn resolve_metadata_item_not_found() {
        let pool = test_support::test_pool().await;
        let service = StreamService::new(pool);

        let err = service
            .resolve_metadata(ItemId::new(), None, None)
            .await
            .expect_err("non-existent item should fail");

        match err {
            StreamError::ItemNotFound(_) => {}
            other => panic!("expected ItemNotFound, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn resolve_metadata_rejects_missing_since() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let item = seed_movie_item(&db.handle, "/media/movies/gone.mp4", 512).await;

        // Manually mark the item as missing.
        mariner_db::models::media_item::mark_missing(&db.pool, &db.handle, item.id.clone(), 1)
            .await
            .expect("mark missing");

        let service = StreamService::new(pool);
        let err = service
            .resolve_metadata(item.id, None, None)
            .await
            .expect_err("missing item should be rejected");

        match err {
            StreamError::FileMissing(_) => {}
            other => panic!("expected FileMissing, got {other:?}"),
        }
    }

    // ------------------------------------------------------------------
    // resolve_content_type
    // ------------------------------------------------------------------

    #[test]
    fn content_type_extension_takes_priority() {
        //  mp4 files should resolve to video/mp4 even when probe says matroska,webm
        let mime = resolve_content_type(Some("matroska,webm"), "/movies/test.mp4");
        assert_eq!(mime, "video/mp4");
    }

    #[test]
    fn content_type_falls_back_to_container() {
        // Unknown extension + known probe container
        let mime = resolve_content_type(Some("matroska,webm"), "/movies/test.xyz");
        assert_eq!(mime, "video/x-matroska");
    }

    #[test]
    fn content_type_no_probe_uses_extension() {
        let mime = resolve_content_type(None, "/movies/test.mp4");
        assert_eq!(mime, "video/mp4");
    }

    #[test]
    fn content_type_fallback_to_octet_stream() {
        let mime = resolve_content_type(None, "/videos/test.xyz");
        assert_eq!(mime, "application/octet-stream");
    }

    #[test]
    fn content_type_audio_mp3() {
        let mime = resolve_content_type(None, "/music/song.mp3");
        assert_eq!(mime, "audio/mpeg");
    }

    #[test]
    fn content_type_audio_flac() {
        let mime = resolve_content_type(None, "/music/track.flac");
        assert_eq!(mime, "audio/flac");
    }

    #[test]
    fn content_type_video_mkv() {
        let mime = resolve_content_type(None, "/videos/episode.mkv");
        assert_eq!(mime, "video/x-matroska");
    }

    #[test]
    fn content_type_container_token_wmv() {
        // The probe might report "asf" — should map to video/x-ms-asf
        let mime = resolve_content_type(Some("asf"), "/movies/test.xyz");
        assert_eq!(mime, "video/x-ms-asf");
    }

    #[test]
    fn content_type_container_mpegts() {
        let mime = resolve_content_type(Some("mpegts"), "/recordings/test.xyz");
        assert_eq!(mime, "video/mp2t");
    }

    #[test]
    fn content_type_audio_aac() {
        let mime = resolve_content_type(None, "/music/podcast.aac");
        assert_eq!(mime, "audio/aac");
    }

    #[test]
    fn content_type_audio_opus() {
        let mime = resolve_content_type(None, "/music/podcast.opus");
        assert_eq!(mime, "audio/opus");
    }

    // ------------------------------------------------------------------
    // parse_range
    // ------------------------------------------------------------------

    #[test]
    fn parse_range_no_header_returns_full() {
        assert_eq!(
            StreamService::parse_range(None, 1000),
            ParseRangeResult::Full
        );
    }

    #[test]
    fn parse_range_open_ended() {
        assert_eq!(
            StreamService::parse_range(Some("bytes=500-"), 1000),
            ParseRangeResult::Partial(ByteRange {
                start: 500,
                end: 999
            })
        );
    }

    #[test]
    fn parse_range_closed() {
        assert_eq!(
            StreamService::parse_range(Some("bytes=0-499"), 1000),
            ParseRangeResult::Partial(ByteRange { start: 0, end: 499 })
        );
    }

    #[test]
    fn parse_range_clamps_end() {
        // Requested end is past EOF — clamp to last byte.
        assert_eq!(
            StreamService::parse_range(Some("bytes=0-2000"), 1000),
            ParseRangeResult::Partial(ByteRange { start: 0, end: 999 })
        );
    }

    #[test]
    fn parse_range_suffix() {
        assert_eq!(
            StreamService::parse_range(Some("bytes=-500"), 1000),
            ParseRangeResult::Partial(ByteRange {
                start: 500,
                end: 999
            })
        );
    }

    #[test]
    fn parse_range_suffix_exceeds_size() {
        // Suffix larger than file — return entire file.
        assert_eq!(
            StreamService::parse_range(Some("bytes=-2000"), 1000),
            ParseRangeResult::Partial(ByteRange { start: 0, end: 999 })
        );
    }

    #[test]
    fn parse_range_start_beyond_size() {
        assert_eq!(
            StreamService::parse_range(Some("bytes=1000-"), 1000),
            ParseRangeResult::Unsatisfiable
        );
    }

    #[test]
    fn parse_range_empty_file_range() {
        assert_eq!(
            StreamService::parse_range(Some("bytes=0-"), 0),
            ParseRangeResult::Unsatisfiable
        );
    }

    #[test]
    fn parse_range_empty_file_suffix() {
        assert_eq!(
            StreamService::parse_range(Some("bytes=-1"), 0),
            ParseRangeResult::Unsatisfiable
        );
    }

    #[test]
    fn parse_range_empty_file_no_header() {
        assert_eq!(StreamService::parse_range(None, 0), ParseRangeResult::Full);
    }

    #[test]
    fn parse_range_first_byte() {
        assert_eq!(
            StreamService::parse_range(Some("bytes=0-0"), 1),
            ParseRangeResult::Partial(ByteRange { start: 0, end: 0 })
        );
    }

    #[test]
    fn parse_range_start_greater_than_end() {
        assert_eq!(
            StreamService::parse_range(Some("bytes=100-0"), 200),
            ParseRangeResult::Unsatisfiable
        );
    }

    #[test]
    fn parse_range_multiple_takes_first() {
        assert_eq!(
            StreamService::parse_range(Some("bytes=0-99, 200-299"), 500),
            ParseRangeResult::Partial(ByteRange { start: 0, end: 99 })
        );
    }

    #[test]
    fn parse_range_invalid_format() {
        assert_eq!(
            StreamService::parse_range(Some("bytes=abc-def"), 1000),
            ParseRangeResult::Unsatisfiable
        );
    }

    #[test]
    fn parse_range_whitespace() {
        assert_eq!(
            StreamService::parse_range(Some("bytes = 0 - 100"), 200),
            ParseRangeResult::Partial(ByteRange { start: 0, end: 100 })
        );
    }

    #[test]
    fn parse_range_non_bytes_unit() {
        // RFC 7233: only "bytes" is supported in v1.
        assert_eq!(
            StreamService::parse_range(Some("tokens=0-100"), 200),
            ParseRangeResult::Unsatisfiable
        );
    }

    #[test]
    fn parse_range_last_byte_exact() {
        // Request exactly the last byte of a single-byte file.
        assert_eq!(
            StreamService::parse_range(Some("bytes=0-0"), 1),
            ParseRangeResult::Partial(ByteRange { start: 0, end: 0 })
        );
    }

    #[test]
    fn parse_range_suffix_zero_count() {
        // bytes=-0 is technically valid but returns nothing → unsatisfiable.
        assert_eq!(
            StreamService::parse_range(Some("bytes=-0"), 1000),
            ParseRangeResult::Unsatisfiable
        );
    }

    // ---- Property tests: untrusted Range headers ----

    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};

    /// Run one property with a fixed seed and a CI-sized case count.
    fn assert_property<S: Strategy>(
        strategy: S,
        check: impl Fn(S::Value) -> Result<(), TestCaseError>,
    ) {
        let config = Config {
            cases: 128,
            ..Config::default()
        };
        let rng = TestRng::deterministic_rng(RngAlgorithm::ChaCha);
        let mut runner = TestRunner::new_with_rng(config, rng);
        runner
            .run(&strategy, check)
            .expect("property must hold for every generated Range header");
    }

    fn arbitrary_range_header() -> impl Strategy<Value = String> {
        prop_oneof![
            4 => proptest::collection::vec(any::<char>(), 0..80).prop_map(String::from_iter),
            1 => proptest::sample::select(vec![
                String::new(),
                "bytes=".to_owned(),
                "bytes=-".to_owned(),
                "bytes=--1".to_owned(),
                "bytes=1-2-3".to_owned(),
                "bytes=abc-def".to_owned(),
                "bytes=18446744073709551616-".to_owned(),
                "bytes=0-18446744073709551616".to_owned(),
                "bytes=-18446744073709551616".to_owned(),
                "bytes=0-0,1-1".to_owned(),
                "items=0-1".to_owned(),
                "bytes=.0-1".to_owned(),
                "\u{0}bytes=0-1".to_owned(),
                "bytes=0-😀".to_owned(),
            ]),
        ]
    }

    /// Any header text is a total input: parsing never panics, and every
    /// `Partial` result is a valid byte range inside the file (start ≤ end <
    /// file_size) — never a reversed or out-of-bounds window.
    #[test]
    fn arbitrary_range_headers_never_panic_and_stay_bounded() {
        assert_property(
            (arbitrary_range_header(), any::<u64>()),
            |(header, file_size)| {
                match StreamService::parse_range(Some(&header), file_size) {
                    ParseRangeResult::Partial(range) => {
                        prop_assert!(file_size > 0, "a zero-byte file satisfies nothing");
                        prop_assert!(range.start <= range.end, "reversed range {range:?}");
                        prop_assert!(range.end < file_size, "range past EOF {range:?}");
                    }
                    ParseRangeResult::Full => {
                        prop_assert!(false, "an explicit header never means Full: {header:?}");
                    }
                    ParseRangeResult::Unsatisfiable => {}
                }
                Ok(())
            },
        );
    }

    /// A syntactically valid closed range maps to exactly the clamped window,
    /// and an invalid window is rejected — no silent widening or reversal.
    #[test]
    fn closed_ranges_map_to_the_clamped_window() {
        assert_property(
            (0u64..1_000_000, 0u64..2_000_000, 1u64..1_000_000),
            |(start, end, file_size)| {
                let header = format!("bytes={start}-{end}");
                let clamped_end = end.min(file_size - 1);
                let expected = if start > clamped_end {
                    ParseRangeResult::Unsatisfiable
                } else {
                    ParseRangeResult::Partial(ByteRange {
                        start,
                        end: clamped_end,
                    })
                };
                prop_assert_eq!(
                    StreamService::parse_range(Some(&header), file_size),
                    expected
                );
                Ok(())
            },
        );
    }

    /// Open-ended (`N-`) and suffix (`-N`) forms map to exactly their window;
    /// a zero suffix or a start at/after EOF is unsatisfiable.
    #[test]
    fn open_ended_and_suffix_ranges_map_to_exact_windows() {
        assert_property(
            (0u64..1_000_000, 0u64..2_000_000, 1u64..1_000_000),
            |(start, count, file_size)| {
                let open = format!("bytes={start}-");
                let expected_open = if start >= file_size {
                    ParseRangeResult::Unsatisfiable
                } else {
                    ParseRangeResult::Partial(ByteRange {
                        start,
                        end: file_size - 1,
                    })
                };
                prop_assert_eq!(
                    StreamService::parse_range(Some(&open), file_size),
                    expected_open
                );

                let suffix = format!("bytes=-{count}");
                let expected_suffix = if count == 0 {
                    ParseRangeResult::Unsatisfiable
                } else {
                    ParseRangeResult::Partial(ByteRange {
                        start: file_size.saturating_sub(count),
                        end: file_size - 1,
                    })
                };
                prop_assert_eq!(
                    StreamService::parse_range(Some(&suffix), file_size),
                    expected_suffix
                );
                Ok(())
            },
        );
    }

    /// Numbers that do not fit in `u64` are rejected, never wrapped or
    /// truncated.
    #[test]
    fn overflowing_and_malformed_numbers_are_rejected() {
        for header in [
            "bytes=18446744073709551616-",
            "bytes=0-18446744073709551616",
            "bytes=-18446744073709551616",
            "bytes=99999999999999999999999999999999-1",
            "bytes=abc-def",
            "bytes=--1",
            "bytes=1-2-3",
        ] {
            assert_eq!(
                StreamService::parse_range(Some(header), 1000),
                ParseRangeResult::Unsatisfiable,
                "{header:?} must be rejected"
            );
        }
    }

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    async fn seed_movie_item(
        handle: &mariner_db::write_actor::WriteActorHandle,
        path: &str,
        size: i64,
    ) -> MediaItem {
        use std::sync::atomic::{AtomicU64, Ordering};
        static LIB_COUNTER: AtomicU64 = AtomicU64::new(0);

        let lib = test_support::seed_library(
            handle,
            &format!("test-lib-{}", LIB_COUNTER.fetch_add(1, Ordering::SeqCst)),
            LibraryType::Movie,
            "",
        )
        .await;

        let item = NewMediaItem::builder()
            .library_id(lib.id)
            .path(path.to_owned())
            .size(size)
            .mtime(1)
            .created_at(1)
            .updated_at(1)
            .build()
            .expect("build NewMediaItem");

        media_item::insert(handle, &item)
            .await
            .expect("insert item")
    }

    async fn seed_metadata(
        handle: &mariner_db::write_actor::WriteActorHandle,
        _pool: &sqlx::SqlitePool,
        item_id: ItemId,
        content_rating: Option<&str>,
    ) {
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            handle,
            &mariner_db::models::NewMediaMetadata::builder()
                .media_item_id(item_id)
                .title("Movie".to_owned())
                .content_rating(content_rating.map(str::to_owned))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("insert metadata");
    }

    // ------------------------------------------------------------------
    // Parental controls
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn resolve_metadata_rejects_restricted_items() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let service = StreamService::new(pool.clone());

        let allowed = seed_movie_item(&db.handle, "/movies/kid.mkv", 1000).await;
        seed_metadata(&db.handle, &pool, allowed.id.clone(), Some("G")).await;
        let restricted = seed_movie_item(&db.handle, "/movies/scary.mkv", 1000).await;
        seed_metadata(&db.handle, &pool, restricted.id.clone(), Some("R")).await;

        let restriction = crate::parental::ContentRestriction::from_max_rating("PG-13");

        // Allowed item streams normally.
        assert!(
            service
                .resolve_metadata(allowed.id, Some(&restriction), None)
                .await
                .is_ok()
        );

        // Restricted item is reported as not found (404 semantics).
        let err = service
            .resolve_metadata(restricted.id.clone(), Some(&restriction), None)
            .await
            .expect_err("restricted item must be rejected");
        assert!(
            matches!(err, StreamError::ItemNotFound(_)),
            "expected ItemNotFound, got {err:?}"
        );

        // Without a restriction it resolves.
        assert!(
            service
                .resolve_metadata(restricted.id, None, None)
                .await
                .is_ok()
        );
    }

    // ------------------------------------------------------------------
    // technical_info (the API crate's transcode decision layer accessor)
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn technical_info_returns_none_for_unprobed_item() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let service = StreamService::new(pool.clone());
        let item = seed_movie_item(&db.handle, "/media/movies/unprobed.mkv", 1024).await;

        let info = service
            .technical_info(item.id)
            .await
            .expect("query should succeed");
        assert!(info.is_none(), "unprobed item has no technical info");
    }

    #[tokio::test]
    async fn technical_info_returns_stored_probe_summary() {
        use mariner_media::probe::{ProbedAudioTrack, ProbedTechnicalInfo};

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let service = StreamService::new(pool.clone());
        let item = seed_movie_item(&db.handle, "/media/movies/probed.mkv", 1024).await;

        let probed = ProbedTechnicalInfo {
            container: Some("matroska,webm".to_string()),
            video_codec: Some("h264".to_string()),
            audio_codec: Some("aac".to_string()),
            video_profile: None,
            video_pix_fmt: None,
            color_transfer: None,
            color_primaries: None,
            audio_channels: None,
            audio_sample_rate: None,
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            video_frame_rate: None,
            duration_seconds: Some(5400.5),
            audio_tracks: vec![ProbedAudioTrack {
                track_index: 0,
                codec: Some("aac".to_string()),
                language: None,
                channels: None,
            }],
            subtitle_tracks: vec![],
            chapters: vec![],
        };
        mariner_db::models::technical_info::store_probe_result(
            &pool,
            &db.handle,
            item.id.clone(),
            &probed,
        )
        .await
        .expect("store probe result");

        let info = service
            .technical_info(item.id)
            .await
            .expect("query should succeed")
            .expect("probed item has technical info");
        assert_eq!(info.container.as_deref(), Some("matroska,webm"));
        assert_eq!(info.video_codec.as_deref(), Some("h264"));
        assert_eq!(info.audio_codec.as_deref(), Some("aac"));
        assert_eq!(info.resolution_width, Some(1920));
        assert_eq!(info.resolution_height, Some(1080));
        assert_eq!(info.duration_seconds, Some(5400.5));
    }

    // ------------------------------------------------------------------
    // serving_plan — the three-way serving decision (: the decision is
    // the service's; the handler only maps the plan to HTTP)
    // ------------------------------------------------------------------

    /// A stub remux runner that copies the source to the target — enough to
    /// build a real cache entry without ffmpeg on `PATH`.
    #[derive(Debug, Default, Clone)]
    struct CopyRemuxRunner {
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl CopyRemuxRunner {
        fn call_count(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[async_trait::async_trait]
    impl crate::services::remux::RemuxRunner for CopyRemuxRunner {
        async fn remux(
            &self,
            input: &Path,
            output: &Path,
            _start_seconds: f64,
            _cancel: tokio_util::sync::CancellationToken,
        ) -> Result<(), crate::services::remux::RemuxRunError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(parent) = output.parent() {
                tokio::fs::create_dir_all(parent).await.map_err(|e| {
                    crate::services::remux::RemuxRunError::SpawnError(e.to_string())
                })?;
            }
            tokio::fs::copy(input, output)
                .await
                .map(|_| ())
                .map_err(|e| crate::services::remux::RemuxRunError::SpawnError(e.to_string()))
        }
    }

    /// A remux runner that fails every run — the graceful-degradation path.
    #[derive(Debug, Default, Clone)]
    struct FailingRemuxRunner;

    #[async_trait::async_trait]
    impl crate::services::remux::RemuxRunner for FailingRemuxRunner {
        async fn remux(
            &self,
            _input: &Path,
            _output: &Path,
            _start_seconds: f64,
            _cancel: tokio_util::sync::CancellationToken,
        ) -> Result<(), crate::services::remux::RemuxRunError> {
            Err(crate::services::remux::RemuxRunError::RemuxFailed {
                status: "exit status: 1".into(),
                stderr: "boom".into(),
            })
        }
    }

    fn probe(
        container: &str,
        video: &str,
        audio: &str,
    ) -> mariner_db::models::technical_info::MediaTechnicalInfo {
        mariner_db::models::technical_info::MediaTechnicalInfo {
            id: crate::MediaTechnicalInfoId::new(),
            media_item_id: crate::ItemId::new(),
            container: Some(container.to_owned()),
            video_codec: Some(video.to_owned()),
            video_profile: None,
            video_pix_fmt: None,
            color_transfer: None,
            color_primaries: None,
            audio_codec: Some(audio.to_owned()),
            audio_channels: None,
            audio_sample_rate: None,
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            video_frame_rate: None,
            duration_seconds: Some(120.0),
            created_at: 1,
            updated_at: 1,
        }
    }

    fn mp4_profile() -> TranscodeProfile {
        TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        }
    }

    fn metadata(path: &str) -> StreamMetadata {
        StreamMetadata {
            file_path: path.to_owned(),
            content_type: "video/x-matroska".into(),
            duration_seconds: 120.0,
            tech_info: None,
        }
    }

    /// A `ServingRequest` with the common fixture values filled in.
    fn req<'a>(
        remux: &'a RemuxService,
        item_id: &'a ItemId,
        meta: &'a StreamMetadata,
        profile: Option<&'a TranscodeProfile>,
        tech_info: Option<&'a mariner_db::models::technical_info::MediaTechnicalInfo>,
        probe: bool,
    ) -> ServingRequest<'a> {
        ServingRequest {
            item_id,
            meta,
            profile,
            tech_info,
            source_size: 12,
            source_mtime_secs: 1,
            start_seconds: 0.0,
            probe,
            may_build: true,
            remux,
        }
    }

    /// The guest (share-token) variant: `may_build` is always false — guests
    /// consume the remux cache but never spawn jobs.
    fn req_guest<'a>(
        remux: &'a RemuxService,
        item_id: &'a ItemId,
        meta: &'a StreamMetadata,
        profile: Option<&'a TranscodeProfile>,
        tech_info: Option<&'a mariner_db::models::technical_info::MediaTechnicalInfo>,
        probe: bool,
    ) -> ServingRequest<'a> {
        ServingRequest {
            may_build: false,
            ..req(remux, item_id, meta, profile, tech_info, probe)
        }
    }

    #[tokio::test]
    async fn serving_plan_no_profile_direct_plays() {
        let remux = RemuxService::new("./data/remux".into(), 2, 3600);
        let plan = StreamService::serving_plan(req(
            &remux,
            &ItemId::new(),
            &metadata("/media/movie.mkv"),
            None,
            None,
            false,
        ))
        .await;
        assert!(matches!(plan, MediaServePlan::Direct));
    }

    #[tokio::test]
    async fn serving_plan_compatible_profile_direct_plays() {
        let remux = RemuxService::new("./data/remux".into(), 2, 3600);
        let tech = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
        let plan = StreamService::serving_plan(req(
            &remux,
            &ItemId::new(),
            &metadata("/media/movie.mp4"),
            Some(&mp4_profile()),
            Some(&tech),
            false,
        ))
        .await;
        assert!(matches!(plan, MediaServePlan::Direct));
    }

    #[tokio::test]
    async fn serving_plan_no_probe_data_direct_plays_safe_default() {
        // No probe data — direct play is the safe default (can_direct_play
        // returns true for None), NOT a transcode.
        let remux = RemuxService::new("./data/remux".into(), 2, 3600);
        let plan = StreamService::serving_plan(req(
            &remux,
            &ItemId::new(),
            &metadata("/media/movie.mkv"),
            Some(&mp4_profile()),
            None,
            false,
        ))
        .await;
        assert!(matches!(plan, MediaServePlan::Direct));
    }

    #[tokio::test]
    async fn serving_plan_non_remuxable_source_transcodes() {
        // mpeg4-in-avi: browser-playable neither directly nor via remux.
        let remux = RemuxService::new("./data/remux".into(), 2, 3600);
        let tech = probe("avi", "mpeg4", "mp3");
        let plan = StreamService::serving_plan(req(
            &remux,
            &ItemId::new(),
            &metadata("/media/movie.avi"),
            Some(&mp4_profile()),
            Some(&tech),
            false,
        ))
        .await;
        assert!(
            matches!(plan, MediaServePlan::Transcode { ref profile } if profile == &mp4_profile()),
            "non-remuxable source must transcode"
        );
    }

    #[tokio::test]
    async fn serving_plan_remuxable_source_grows_on_first_get() {
        let runner = std::sync::Arc::new(CopyRemuxRunner::default());
        let cache = tempfile::tempdir().expect("cache tempdir");
        let remux = RemuxService::with_runner(runner.clone(), cache.path().to_path_buf(), 2, 3600);
        let item_id = ItemId::new();
        // The source must exist on disk for the copy runner.
        let source_dir = tempfile::tempdir().expect("source tempdir");
        let source_path = source_dir.path().join("movie.mkv");
        tokio::fs::write(&source_path, b"source-bytes")
            .await
            .expect("write source");
        let tech = probe("matroska,webm", "h264", "aac");

        let plan = StreamService::serving_plan(req(
            &remux,
            &item_id,
            &metadata(source_path.to_str().expect("path")),
            Some(&mp4_profile()),
            Some(&tech),
            false,
        ))
        .await;

        // A first play resolves to the growing state (the job is spawned as a
        // background task — the decision never blocks on it).
        let MediaServePlan::RemuxGrowing {
            handle: Some(handle),
        } = plan
        else {
            panic!("first remux play must grow: {plan:?}");
        };
        // The growing stream reads the partial; once the job exits the file is
        // complete — settle and confirm the cache entry.
        let mut spins = 0;
        while !handle.exited() && spins < 10_000 {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            spins += 1;
        }
        assert!(handle.succeeded(), "copy runner must complete");

        // The next request is a cache hit.
        let plan = StreamService::serving_plan(req(
            &remux,
            &item_id,
            &metadata(source_path.to_str().expect("path")),
            Some(&mp4_profile()),
            Some(&tech),
            false,
        ))
        .await;
        assert!(matches!(plan, MediaServePlan::RemuxComplete { .. }));
        assert_eq!(runner.call_count(), 1, "the cached file must not re-run");
    }

    #[tokio::test]
    async fn serving_plan_probe_reports_state_without_building() {
        let runner = std::sync::Arc::new(CopyRemuxRunner::default());
        let cache = tempfile::tempdir().expect("cache tempdir");
        let remux = RemuxService::with_runner(runner.clone(), cache.path().to_path_buf(), 2, 3600);
        let item_id = ItemId::new();
        let tech = probe("matroska,webm", "h264", "aac");
        let meta = metadata("/media/movie.mkv");

        // Probe (HEAD) on an unbuilt target: reports growing with NO handle —
        // nothing was spawned.
        let plan = StreamService::serving_plan(req(
            &remux,
            &item_id,
            &meta,
            Some(&mp4_profile()),
            Some(&tech),
            true,
        ))
        .await;
        assert!(matches!(
            plan,
            MediaServePlan::RemuxGrowing { handle: None }
        ));
        assert_eq!(runner.call_count(), 0, "a probe must never spawn a remux");

        // A probe on a completed target reports the finalized state.
        let target = remux.remux_path(&item_id, 12, 1, 0.0);
        tokio::fs::create_dir_all(target.parent().expect("parent"))
            .await
            .expect("cache dir");
        tokio::fs::write(&target, b"cached")
            .await
            .expect("cache write");
        tokio::fs::write(RemuxService::done_marker_for(&target), b"")
            .await
            .expect("marker write");

        let plan = StreamService::serving_plan(req(
            &remux,
            &item_id,
            &meta,
            Some(&mp4_profile()),
            Some(&tech),
            true,
        ))
        .await;
        assert!(matches!(plan, MediaServePlan::RemuxComplete { .. }));
        assert_eq!(runner.call_count(), 0, "a probe must never spawn a remux");
    }

    #[tokio::test]
    async fn serving_plan_guest_consumes_but_never_builds_remux() {
        // Guests (share-token flows) may consume an existing cache entry but
        // never spawn a remux job (forty-five-fc High): an unbuilt target
        // falls back to transcode even on GET, a probe reports the same
        // fallback (the finalize poll must not wait on a job that won't
        // start), and a completed target serves as usual.
        let runner = std::sync::Arc::new(CopyRemuxRunner::default());
        let cache = tempfile::tempdir().expect("cache tempdir");
        let remux = RemuxService::with_runner(runner.clone(), cache.path().to_path_buf(), 2, 3600);
        let item_id = ItemId::new();
        let tech = probe("matroska,webm", "h264", "aac");
        let meta = metadata("/media/movie.mkv");

        // GET on an unbuilt target: transcode fallback, nothing spawned.
        let plan = StreamService::serving_plan(req_guest(
            &remux,
            &item_id,
            &meta,
            Some(&mp4_profile()),
            Some(&tech),
            false,
        ))
        .await;
        assert!(
            matches!(plan, MediaServePlan::Transcode { .. }),
            "guests must not build: {plan:?}"
        );
        assert_eq!(runner.call_count(), 0, "guests never spawn a remux job");

        // Probe (HEAD) on the same unbuilt target reports the transcode
        // fallback, so the client's finalize poll stops instead of waiting.
        let plan = StreamService::serving_plan(req_guest(
            &remux,
            &item_id,
            &meta,
            Some(&mp4_profile()),
            Some(&tech),
            true,
        ))
        .await;
        assert!(
            matches!(plan, MediaServePlan::Transcode { .. }),
            "guest probe must report the fallback: {plan:?}"
        );

        // A completed target serves through the normal cache hit.
        let target = remux.remux_path(&item_id, 12, 1, 0.0);
        tokio::fs::create_dir_all(target.parent().expect("parent"))
            .await
            .expect("cache dir");
        tokio::fs::write(&target, b"cached")
            .await
            .expect("cache write");
        tokio::fs::write(RemuxService::done_marker_for(&target), b"")
            .await
            .expect("marker write");
        let plan = StreamService::serving_plan(req_guest(
            &remux,
            &item_id,
            &meta,
            Some(&mp4_profile()),
            Some(&tech),
            false,
        ))
        .await;
        assert!(
            matches!(plan, MediaServePlan::RemuxComplete { .. }),
            "guests still get completed cache entries: {plan:?}"
        );
        assert_eq!(runner.call_count(), 0);
    }

    #[tokio::test]
    async fn serving_plan_remux_failure_falls_back_to_transcode() {
        let runner = std::sync::Arc::new(FailingRemuxRunner);
        let cache = tempfile::tempdir().expect("cache tempdir");
        let remux = RemuxService::with_runner(runner, cache.path().to_path_buf(), 2, 3600);
        let item_id = ItemId::new();
        let source_dir = tempfile::tempdir().expect("source tempdir");
        let source_path = source_dir.path().join("movie.mkv");
        tokio::fs::write(&source_path, b"source-bytes")
            .await
            .expect("write source");
        let tech = probe("matroska,webm", "h264", "aac");
        let meta = metadata(source_path.to_str().expect("path"));

        // The FIRST request spawns the job and streams the growing file — the
        // failure surfaces asynchronously when the background task exits.
        let first = StreamService::serving_plan(req(
            &remux,
            &item_id,
            &meta,
            Some(&mp4_profile()),
            Some(&tech),
            false,
        ))
        .await;
        let MediaServePlan::RemuxGrowing {
            handle: Some(handle),
        } = first
        else {
            panic!("first request must grow: {first:?}");
        };
        let mut spins = 0;
        while !handle.exited() && spins < 10_000 {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            spins += 1;
        }
        assert!(!handle.succeeded(), "the failing runner must fail");

        // The `.failed` tombstone routes the NEXT request to the transcode
        // fallback instead of spawning another doomed job.
        let second = StreamService::serving_plan(req(
            &remux,
            &item_id,
            &meta,
            Some(&mp4_profile()),
            Some(&tech),
            false,
        ))
        .await;
        assert!(
            matches!(second, MediaServePlan::Transcode { ref profile } if profile == &mp4_profile()),
            "a failed remux must degrade to a transcode, not retry forever: {second:?}"
        );
    }
}
