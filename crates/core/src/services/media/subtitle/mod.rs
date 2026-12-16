//! Subtitle service: makes every track for an item available to browsers as
//! WebVTT.
//!
//! On the first `list` it discovers embedded streams and co-located sidecars and
//! persists the rows, so discovery runs once per item. Serving then extracts or
//! converts to WebVTT on demand and caches the result; native VTT sources are
//! served untouched. All subprocess work goes through the injectable
//! [`SubtitleRunner`] so tests can substitute a stub.

use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::parental::assert_item_viewable;
use crate::{ItemId, SubtitleId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_item;
use mariner_db::models::subtitle::{self, NewSubtitle, Subtitle, SubtitleSource};
use mariner_db::write_actor::WriteActorHandle;
use mariner_media::subtitles::{
    SubtitleError, SubtitleFormat, SubtitleRunner, format_from_codec, format_from_extension,
    format_from_string, format_label, match_sidecar_stem, native_extension,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Semaphore;

/// Mirrors `Config`'s `subtitles.cache_dir` default (kept in sync manually); used
/// when a service is built without explicit config, e.g. in tests.
pub const DEFAULT_SUBTITLES_CACHE_DIR: &str = "./data/subtitles";

/// Extraction and conversion job cap. Subtitle work is light, but each request
/// still spawns an ffmpeg process, and the semaphore stops a burst of first
/// requests from spawning unbounded children.
const MAX_CONCURRENT_SUBTITLE_JOBS: usize = 4;

/// Shard count for the per-track locks: one mutex per shard, never per track.
const TRACK_LOCK_SHARDS: usize = 256;

/// A client controls the download candidate, so this bound (with the gateway's
/// per-provider rate limit) caps the cache and shared provider quota one item can
/// consume.
const MAX_DOWNLOADED_SUBTITLES_PER_ITEM: i64 = 25;

#[derive(Debug, Clone)]
pub struct ServedSubtitle {
    /// Always a WebVTT file.
    pub path: PathBuf,
}

/// A resolved subtitle burn-in source for a transcode (HLS or prepared copy).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubtitleBurnIn {
    /// A standalone text file rendered with ffmpeg's `subtitles=` filter.
    Text(PathBuf),
    /// An embedded bitmap stream (PGS/DVD), overlaid on CPU frames before the
    /// video is scaled/encoded.
    EmbeddedBitmap { stream_index: i64 },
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

/// Works on `"imdb-tt0903747"` and a bare `"tt0903747"`.
fn strip_imdb(key: &str) -> Option<String> {
    let idx = key.find("tt")?;
    let id = &key[idx..];
    if id.len() > 2 && id[2..].chars().all(|c| c.is_ascii_digit()) {
        Some(id.to_owned())
    } else {
        None
    }
}

/// Works on `"tmdb-movie-123"` and `"tmdb-123"`.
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

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum SubtitleServiceError {
    #[error("media item not found: {0}")]
    ItemNotFound(String),

    #[error("file is marked missing (scanner removed it): {0}")]
    FileMissing(String),

    #[error("subtitle track not found: {0}")]
    TrackNotFound(String),

    #[error("subtitle format is not convertible to WebVTT: {0}")]
    UnsupportedFormat(String),

    #[error(transparent)]
    Runner(#[from] SubtitleError),

    #[error("database error: {0}")]
    DatabaseError(String),

    #[error("subtitle cache I/O error: {0}")]
    IoError(String),

    #[error("subtitle download is not enabled")]
    DownloadDisabled,

    #[error("subtitle download failed: {0}")]
    DownloadFailed(String),

    #[error("too many downloaded subtitles for this item")]
    DownloadQuotaExceeded,

    #[error("this subtitle track cannot be deleted: {0}")]
    NotDeletable(String),

    #[error(transparent)]
    Provider(#[from] mariner_providers::subtitles::SubtitleProviderError),

    #[error(transparent)]
    Gateway(#[from] mariner_providers::subtitles::SubtitleGatewayError),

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

#[derive(Clone)]
pub struct SubtitleService {
    pool: sqlx::SqlitePool,
    write_actor: Option<WriteActorHandle>,
    runner: Arc<dyn SubtitleRunner>,
    cache_dir: PathBuf,
    semaphore: Arc<Semaphore>,
    /// Serializes first-request discovery so two concurrent `list()` calls for the
    /// same undiscovered item cannot both spawn ffprobe.
    discovery_locks: Arc<std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    /// Serializes `serve` and the background warmer so they never write the same
    /// `.vtt` at once. Sharded for bounded memory; a collision only occasionally
    /// serializes two unrelated tracks.
    track_locks: Arc<Vec<tokio::sync::Mutex<()>>>,
    /// `None` means provider search/download is off.
    gateway: Option<mariner_providers::subtitles::SubtitleGateway>,
    pre_extract: bool,
    download_languages: Vec<String>,
    /// Requests an on-demand probe for an item whose embedded rows are missing.
    probe: Option<crate::services::probe::ProbeService>,
}

impl SubtitleService {
    /// The default runner (ffprobe/ffmpeg from `PATH`) and cache directory.
    pub fn new(pool: sqlx::SqlitePool) -> Self {
        Self::with_runner_and_cache_dir(
            pool,
            Arc::new(mariner_media::subtitles::FfmpegSubtitleRunner::new()),
            PathBuf::from(DEFAULT_SUBTITLES_CACHE_DIR),
        )
    }

    /// A specific runner (tests) with the default cache directory.
    pub fn with_runner(pool: sqlx::SqlitePool, runner: Arc<dyn SubtitleRunner>) -> Self {
        Self::with_runner_and_cache_dir(pool, runner, PathBuf::from(DEFAULT_SUBTITLES_CACHE_DIR))
    }

    /// The default runner with an explicit cache directory (production, from
    /// `config.subtitles.cache_dir`).
    pub fn with_cache_dir(pool: sqlx::SqlitePool, cache_dir: PathBuf) -> Self {
        Self::with_runner_and_cache_dir(
            pool,
            Arc::new(mariner_media::subtitles::FfmpegSubtitleRunner::new()),
            cache_dir,
        )
    }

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
            probe: None,
        }
    }

    /// Attach the probe service for on-demand probing of unprobed items.
    pub fn with_probe_service(mut self, probe: crate::services::probe::ProbeService) -> Self {
        self.probe = Some(probe);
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

    pub fn with_download_languages(mut self, languages: Vec<String>) -> Self {
        self.download_languages = languages;
        self
    }

    /// Called from main.rs after AppState construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Every write call site goes through this rather than `self.write_actor`.
    fn wa(&self) -> Result<&WriteActorHandle, SubtitleServiceError> {
        self.write_actor.as_ref().ok_or_else(|| {
            SubtitleServiceError::DatabaseError(
                "write_actor not set — call with_write_actor() before any write".into(),
            )
        })
    }

    /// The authorization gate for every subtitle surface: parental `restriction`
    /// first, then the optional viewer's library grant. A missing item, an
    /// ungranted one and a restricted one are indistinguishable, all surfacing as
    /// `ItemNotFound`. `viewer` is `None` for system/guest-token contexts.
    async fn authorize_item(
        &self,
        item_id: &ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<media_item::MediaItem, SubtitleServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some((user_id, is_admin)) = viewer
            && !access::can_access_library(&self.pool, is_admin, user_id, &item.library_id)
                .await
                .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?
        {
            return Err(SubtitleServiceError::ItemNotFound(item_id.to_string()));
        }
        Ok(item)
    }

    /// [`Self::authorize_item`] plus "the scanner has not removed the file".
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
