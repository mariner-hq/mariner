//! Streaming service — direct-play file serving metadata.
//!
//! One business capability: resolve the metadata needed to serve a media file
//! over HTTP — item lookup, missing-file guard, content-type resolution, and
//! Range-header parsing. File I/O and HTTP response construction stay in the
//! API handler.
//!
//! # Content-type resolution order
//!
//! 1. **File extension** (most precise — disambiguates multi-format containers
//!    like `"mov,mp4,m4a,3gp,3g2,mj2"` reported by ffprobe).
//! 2. **Probe container** tokens from ffprobe's `format.format_name`
//!    (comma-separated fallback).
//! 3. **`application/octet-stream`** (last resort).

use crate::domain::{ItemId, UserId};
use crate::models::error::ModelError;
use crate::models::technical_info;
use crate::models::{media_item, MediaItem};
use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use std::path::Path;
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

/// Errors specific to the streaming capability.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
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
    /// `viewer`/`is_admin` enforce the MAR-033 grants model: an ungranted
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
        })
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
        // whitespace between "bytes" and "=" (RFC 7233 §2.1).
        let lower = header.to_lowercase();
        let after_prefix = lower.trim_start_matches("bytes").trim_start();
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

/// Map a file extension (lowercased, without the dot) to its MIME type.
///
/// Mirrors the scanner's hardcoded extension lists for exhaustive coverage.
fn mime_from_extension(ext: &str) -> Option<&'static str> {
    match ext {
        // Video
        "mp4" | "m4v" => Some("video/mp4"),
        "mkv" => Some("video/x-matroska"),
        "avi" => Some("video/x-msvideo"),
        "mov" => Some("video/quicktime"),
        "wmv" => Some("video/x-ms-asf"),
        "flv" => Some("video/x-flv"),
        "webm" => Some("video/webm"),
        "mpg" | "mpeg" => Some("video/mpeg"),
        "ts" | "m2ts" => Some("video/mp2t"),
        "iso" => Some("application/x-iso9660-image"),
        "ogv" => Some("video/ogg"),
        // Audio
        "mp3" => Some("audio/mpeg"),
        "flac" => Some("audio/flac"),
        "wav" => Some("audio/wav"),
        "aac" => Some("audio/aac"),
        "ogg" => Some("audio/ogg"),
        "wma" => Some("audio/x-ms-wma"),
        "m4a" => Some("audio/mp4"),
        "opus" => Some("audio/opus"),
        "aiff" => Some("audio/aiff"),
        "dsf" => Some("audio/dsf"),
        "dff" => Some("audio/dff"),
        _ => None,
    }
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
        .map(|e| e.to_lowercase())
        .unwrap_or_default();

    if let Some(mime) = mime_from_extension(&ext) {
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
    use crate::domain::ItemId;
    use crate::models::media_item::NewMediaItem;
    use crate::models::LibraryType;
    use crate::test_support;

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
        crate::models::media_item::mark_missing(&db.pool, &db.handle, item.id.clone(), 1)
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
        // .mp4 files should resolve to video/mp4 even when probe says matroska,webm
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

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    async fn seed_movie_item(
        handle: &crate::write_actor::WriteActorHandle,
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
        handle: &crate::write_actor::WriteActorHandle,
        _pool: &sqlx::SqlitePool,
        item_id: ItemId,
        content_rating: Option<&str>,
    ) {
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            handle,
            &crate::models::NewMediaMetadata::builder()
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
        assert!(service
            .resolve_metadata(allowed.id, Some(&restriction), None)
            .await
            .is_ok());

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
        assert!(service
            .resolve_metadata(restricted.id, None, None)
            .await
            .is_ok());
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
        use crate::probe::{ProbedAudioTrack, ProbedTechnicalInfo};

        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let service = StreamService::new(pool.clone());
        let item = seed_movie_item(&db.handle, "/media/movies/probed.mkv", 1024).await;

        let probed = ProbedTechnicalInfo {
            container: Some("matroska,webm".to_string()),
            video_codec: Some("h264".to_string()),
            audio_codec: Some("aac".to_string()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(5400.5),
            audio_tracks: vec![ProbedAudioTrack {
                track_index: 0,
                codec: Some("aac".to_string()),
                language: None,
                channels: None,
            }],
            subtitle_tracks: vec![],
        };
        crate::models::technical_info::store_probe_result(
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
}
