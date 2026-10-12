//! Subtitle service — discovery, extraction, and WebVTT conversion.
//!
//! One business capability: make every subtitle track for a media item
//! available to browsers as WebVTT. The service owns the on-demand pipeline:
//!
//! 1. **Discovery** (first `GET /items/{id}/subtitles`): enumerate embedded
//!    subtitle streams via ffprobe and co-located sidecar files
//!    srt/.ass/.vtt matching the media filename). Rows persist in the
//!    `subtitles` table, so discovery runs once per item — never during
//!    scanning or enrichment.
//! 2. **Extraction** (first serve of an embedded track): ffmpeg extracts the
//!    stream to a standalone file in its native format, cached on disk.
//! 3. **Conversion** (first serve of an SRT/ASS track): ffmpeg converts to
//!    WebVTT, cached on disk. Native-VTT sources are served as-is without
//!    invoking ffmpeg.
//!
//! All subprocess work goes through the injectable [`SubtitleRunner`] so
//! tests can substitute a stub. Cache files live under a configurable cache
//! directory (`subtitles.cache_dir`, default `./data/subtitles`).

use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use crate::{ItemId, SubtitleId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item;
use mariner_db::models::subtitle::{self, NewSubtitle, Subtitle, SubtitleSource};
use mariner_db::write_actor::WriteActorHandle;
use mariner_media::subtitles::{
    format_from_codec, format_from_extension, format_from_string, format_label, match_sidecar_stem,
    native_extension, SubtitleError, SubtitleFormat, SubtitleRunner,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Semaphore;

/// Default cache directory for extracted/converted subtitle files.
///
/// Mirrors `Config`'s `subtitles.cache_dir` default (kept in sync manually —
/// config.rs owns the field, this constant is used when a service is built
/// without explicit config, e.g. tests).
pub const DEFAULT_SUBTITLES_CACHE_DIR: &str = "./data/subtitles";

/// Maximum number of concurrent ffmpeg subtitle jobs (extraction +
/// conversion).
///
/// Subtitle work is much lighter than video transcoding, but it still spawns
/// an ffmpeg process per request — a semaphore prevents a burst of first
/// requests from spawning unbounded processes. Same pattern as
/// `TranscodeService` (2) and `ProbeService` (8).
const MAX_CONCURRENT_SUBTITLE_JOBS: usize = 4;

/// Number of shards for the per-track materialization locks — bounded memory
/// (one mutex per shard, never one per track).
const TRACK_LOCK_SHARDS: usize = 256;

/// Maximum provider-`downloaded` subtitle rows one item may accumulate.
///
/// A client controls the download candidate, so this bound (with the gateway's
/// per-provider rate limit) caps how much cache and shared provider quota a
/// single item can consume.
const MAX_DOWNLOADED_SUBTITLES_PER_ITEM: i64 = 25;

/// A servable subtitle file — the API handler reads `path` and serves it.
#[derive(Debug, Clone)]
pub struct ServedSubtitle {
    /// Absolute path to the WebVTT file to serve (always `.vtt`).
    pub path: PathBuf,
}

/// Sniff a downloaded subtitle's format from its bytes.
fn sniff_format(bytes: &[u8]) -> SubtitleFormat {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
    if head.trim_start().starts_with("WEBVTT") {
        SubtitleFormat::Vtt
    } else if head.contains("[Script Info]") {
        SubtitleFormat::Ass
    } else {
        SubtitleFormat::Srt
    }
}

/// Extract the `tt…` IMDb id from a canonical `provider_ids` key
/// (`"imdb-tt0903747"` or a bare `"tt0903747"`).
fn strip_imdb(key: &str) -> Option<String> {
    let idx = key.find("tt")?;
    let id = &key[idx..];
    if id.len() > 2 && id[2..].chars().all(|c| c.is_ascii_digit()) {
        Some(id.to_owned())
    } else {
        None
    }
}

/// Extract the numeric TMDb id from a canonical key (`"tmdb-movie-123"` /
/// `"tmdb-123"`).
fn strip_tmdb(key: &str) -> Option<String> {
    let last = key.rsplit('-').next()?;
    if !last.is_empty() && last.chars().all(|c| c.is_ascii_digit()) {
        Some(last.to_owned())
    } else {
        None
    }
}

/// Keep a provider file id filesystem-safe.
fn sanitize_download_id(id: &str) -> String {
    let safe: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe.is_empty() {
        "subtitle".to_owned()
    } else {
        safe
    }
}

/// Errors from the subtitle service layer.
#[derive(Error, Debug)]
pub enum SubtitleServiceError {
    /// The media item does not exist in the database.
    #[error("media item not found: {0}")]
    ItemNotFound(String),

    /// The scanner has marked the file as missing from disk (`missing_since` is set).
    #[error("file is marked missing (scanner removed it): {0}")]
    FileMissing(String),

    /// The subtitle track does not exist for this media item.
    #[error("subtitle track not found: {0}")]
    TrackNotFound(String),

    /// The track's format cannot be converted to WebVTT (e.g. bitmap subs).
    #[error("subtitle format is not convertible to WebVTT: {0}")]
    UnsupportedFormat(String),

    /// The subprocess layer failed (ffprobe/ffmpeg missing or failing).
    #[error(transparent)]
    Runner(#[from] SubtitleError),

    /// A database-level error occurred.
    #[error("database error: {0}")]
    DatabaseError(String),

    /// A filesystem-level error occurred (cache dir, directory scan, …).
    #[error("subtitle cache I/O error: {0}")]
    IoError(String),

    /// Provider download is not enabled/configured.
    #[error("subtitle download is not enabled")]
    DownloadDisabled,

    /// A provider download failed or produced an unusable payload.
    #[error("subtitle download failed: {0}")]
    DownloadFailed(String),

    /// The item already has the maximum number of provider-downloaded tracks.
    #[error("too many downloaded subtitles for this item")]
    DownloadQuotaExceeded,

    /// The track cannot be deleted (only provider-downloaded tracks can).
    #[error("this subtitle track cannot be deleted: {0}")]
    NotDeletable(String),

    /// A subtitle provider failed.
    #[error(transparent)]
    Provider(#[from] mariner_providers::subtitles::SubtitleProviderError),

    /// The subtitle provider gateway failed.
    #[error(transparent)]
    Gateway(#[from] mariner_providers::subtitles::SubtitleGatewayError),

    /// An invariant violation that should be impossible.
    #[error("internal error: {0}")]
    Internal(String),
}

impl From<ModelError> for SubtitleServiceError {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::MediaItemNotFound(id) => SubtitleServiceError::ItemNotFound(id),
            ModelError::SubtitleNotFound(id) => SubtitleServiceError::TrackNotFound(id),
            other => SubtitleServiceError::DatabaseError(other.to_string()),
        }
    }
}

/// Subtitle capability: discover, extract, convert, and serve.
#[derive(Clone)]
pub struct SubtitleService {
    pool: sqlx::SqlitePool,
    write_actor: Option<WriteActorHandle>,
    runner: Arc<dyn SubtitleRunner>,
    cache_dir: PathBuf,
    semaphore: Arc<Semaphore>,
    /// Per-item discovery locks — serializes first-request discovery so two
    /// concurrent `list()` calls for the same undiscovered item cannot both
    /// spawn ffprobe. See [`SubtitleService::acquire_discovery_lock`].
    discovery_locks: Arc<std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    /// Per-track materialization locks — serializes `serve` and the background
    /// warmer so they never write the same `.vtt` cache file concurrently.
    /// Fixed-size shards: bounded memory (collisions only occasionally
    /// serialize two unrelated tracks).
    track_locks: Arc<Vec<tokio::sync::Mutex<()>>>,
    /// External provider gateway for search/download (None = feature off).
    gateway: Option<mariner_providers::subtitles::SubtitleGateway>,
    /// Pre-extract discovered embedded text tracks in the background.
    pre_extract: bool,
    /// Preferred languages for provider search.
    download_languages: Vec<String>,
    /// Probe worker pool — used to request an on-demand probe for an item whose
    /// embedded subtitle rows have not been written yet.
    probe_pool: Option<crate::services::probe::ProbeWorkerPool>,
}

impl SubtitleService {
    /// Create a subtitle service with the default runner (real ffprobe/ffmpeg
    /// from `PATH`) and the default cache directory.
    pub fn new(pool: sqlx::SqlitePool) -> Self {
        Self::with_runner_and_cache_dir(
            pool,
            Arc::new(mariner_media::subtitles::FfmpegSubtitleRunner::new()),
            PathBuf::from(DEFAULT_SUBTITLES_CACHE_DIR),
        )
    }

    /// Create a service with a specific runner (tests) and the default cache
    /// directory.
    pub fn with_runner(pool: sqlx::SqlitePool, runner: Arc<dyn SubtitleRunner>) -> Self {
        Self::with_runner_and_cache_dir(pool, runner, PathBuf::from(DEFAULT_SUBTITLES_CACHE_DIR))
    }

    /// Create a service with the default runner and an explicit cache
    /// directory (production — from `config.subtitles.cache_dir`).
    pub fn with_cache_dir(pool: sqlx::SqlitePool, cache_dir: PathBuf) -> Self {
        Self::with_runner_and_cache_dir(
            pool,
            Arc::new(mariner_media::subtitles::FfmpegSubtitleRunner::new()),
            cache_dir,
        )
    }

    /// Create a service with explicit runner and cache directory.
    pub fn with_runner_and_cache_dir(
        pool: sqlx::SqlitePool,
        runner: Arc<dyn SubtitleRunner>,
        cache_dir: PathBuf,
    ) -> Self {
        Self {
            pool,
            write_actor: None,
            runner,
            cache_dir,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_SUBTITLE_JOBS)),
            discovery_locks: Arc::new(std::sync::Mutex::new(HashMap::new())),
            track_locks: Arc::new(
                (0..TRACK_LOCK_SHARDS)
                    .map(|_| tokio::sync::Mutex::new(()))
                    .collect(),
            ),
            gateway: None,
            pre_extract: true,
            download_languages: Vec::new(),
            probe_pool: None,
        }
    }

    /// Attach a probe worker pool for on-demand probing of unprobed items.
    pub fn with_probe_pool(mut self, probe_pool: crate::services::probe::ProbeWorkerPool) -> Self {
        self.probe_pool = Some(probe_pool);
        self
    }

    /// Attach the external subtitle provider gateway.
    pub fn with_gateway(mut self, gateway: mariner_providers::subtitles::SubtitleGateway) -> Self {
        self.gateway = Some(gateway);
        self
    }

    /// Enable/disable background pre-extraction of embedded tracks.
    pub fn with_pre_extract(mut self, pre_extract: bool) -> Self {
        self.pre_extract = pre_extract;
        self
    }

    /// Preferred languages for provider search.
    pub fn with_download_languages(mut self, languages: Vec<String>) -> Self {
        self.download_languages = languages;
        self
    }

    /// Attach a WriteActor handle. Called from main.rs after AppState
    /// construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Private accessor — all write call sites use this instead of directly
    /// referencing `self.write_actor`.
    fn wa(&self) -> Result<&WriteActorHandle, SubtitleServiceError> {
        self.write_actor.as_ref().ok_or_else(|| {
            SubtitleServiceError::DatabaseError(
                "write_actor not set — call with_write_actor() before any write".into(),
            )
        })
    }

    /// The shared item-authorization gate for every subtitle surface.
    ///
    /// Enforces the caller's parental `restriction`, then the optional viewer's
    /// library grant. A missing item, one in a library the viewer has no grant
    /// for, and one above the ceiling are indistinguishable to the caller —
    /// all surface as `ItemNotFound`. `viewer` is `None` for system/guest-token
    /// contexts, which are authorized elsewhere. Returns the loaded item so the
    /// caller reuses one lookup.
    async fn authorize_item(
        &self,
        item_id: &ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<media_item::MediaItem, SubtitleServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some((user_id, is_admin)) = viewer {
            if !access::can_access_library(&self.pool, is_admin, user_id, &item.library_id)
                .await
                .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?
            {
                return Err(SubtitleServiceError::ItemNotFound(item_id.to_string()));
            }
        }
        Ok(item)
    }

    /// [`Self::authorize_item`] plus the "the scanner has not removed the file"
    /// check — the gate for every surface that reads the media file itself.
    async fn authorize_present_item(
        &self,
        item_id: &ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<media_item::MediaItem, SubtitleServiceError> {
        let item = self.authorize_item(item_id, restriction, viewer).await?;
        if item.missing_since.is_some() {
            return Err(SubtitleServiceError::FileMissing(item_id.to_string()));
        }
        Ok(item)
    }
}

mod discovery;
mod materialize;
mod provider;

#[cfg(test)]
mod tests;
