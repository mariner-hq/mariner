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
    SubtitleError, SubtitleFormat, SubtitleRunner,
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

/// A sidecar file discovered next to a media file.
#[derive(Debug, Clone)]
struct DiscoveredSidecar {
    path: PathBuf,
    language: Option<String>,
    /// Lowercased extension without the dot ("srt"/"ass"/"vtt").
    extension: String,
    forced: bool,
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

    /// List every discoverable subtitle track for a media item.
    ///
    /// On the first request for an item this runs discovery (ffprobe for
    /// embedded streams + a directory scan for sidecars) and persists the
    /// rows; later requests read the cached rows. A discovery failure for
    /// embedded streams degrades to sidecar-only (warned, not failed) — the
    /// file may be unprobeable while its sidecars are still servable.
    ///
    /// Rejects items that are not found or marked missing by the scanner. A
    /// `restriction` reports restricted items as not found. `viewer`/`is_admin`
    /// enforce the grants model: an ungranted standard user gets the
    /// same 404 as a missing item (`viewer` is `None` for guest share tokens,
    /// which are authorized by their token scope).
    pub async fn list(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<Vec<Subtitle>, SubtitleServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &item.library_id)
                .await
                .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?
            {
                return Err(SubtitleServiceError::ItemNotFound(item_id.to_string()));
            }
        }
        if item.missing_since.is_some() {
            return Err(SubtitleServiceError::FileMissing(item_id.to_string()));
        }

        // Serialize first-request discovery per item (see
        // `acquire_discovery_lock`). Without this, concurrent list calls for
        // an undiscovered item would all see "no rows" below and each spawn
        // its own ffprobe + sidecar scan. `INSERT OR IGNORE` would dedupe
        // the rows, but the subprocess work — the expensive part — must run
        // exactly once. Already-discovered items pass through uncontended.
        let _discovery = self.acquire_discovery_lock(item_id.clone()).await;

        let existing = subtitle::find_by_media_item_id(&self.pool, item_id.clone()).await?;
        let has_embedded = existing
            .iter()
            .any(|s| s.source == SubtitleSource::Embedded);
        let has_external = existing
            .iter()
            .any(|s| s.source == SubtitleSource::External);
        let probed = mariner_db::models::technical_info::find_optional_by_media_item_id(
            &self.pool,
            item_id.clone(),
        )
        .await
        .map_err(SubtitleServiceError::from)?
        .is_some();

        // Embedded tracks are owned by the probe write path (unified table).
        // Fall back to the injected runner only when the item has not been
        // probed and no embedded rows exist yet (tests / probe disabled).
        let mut embedded = Vec::new();
        if !probed && !has_embedded {
            if let Some(probe_pool) = &self.probe_pool {
                probe_pool
                    .enqueue(vec![crate::services::probe::ProbeTask {
                        library_id: item.library_id.clone(),
                        item_id: item_id.clone(),
                        path: item.path.clone(),
                        mtime: item.mtime,
                        generation: 0,
                    }])
                    .await;
            } else {
                embedded = match self.runner.discover_embedded(Path::new(&item.path)).await {
                    Ok(streams) => streams,
                    Err(e) => {
                        tracing::warn!(
                            item_id = %item_id,
                            path = %item.path,
                            error = %e,
                            "embedded subtitle discovery failed — sidecars only"
                        );
                        Vec::new()
                    }
                };
            }
        }

        // Sidecars: one cheap directory scan until any external row exists.
        let sidecars = if has_external {
            Vec::new()
        } else {
            Self::discover_sidecars(Path::new(&item.path)).await
        };

        if embedded.is_empty() && sidecars.is_empty() {
            let rows = subtitle::find_by_media_item_id(&self.pool, item_id.clone()).await?;
            self.spawn_warm(item_id, item.path.clone(), rows.clone());
            return Ok(rows);
        }

        let now = crate::util::now_secs()?;

        for stream in embedded {
            let format = stream
                .codec
                .as_deref()
                .map(format_from_codec)
                .unwrap_or(SubtitleFormat::Unsupported);
            subtitle::insert_or_ignore(
                self.wa()?,
                &NewSubtitle {
                    media_item_id: item_id.clone(),
                    language: stream.language,
                    title: stream.title,
                    format: format_label(format, stream.codec.as_deref()),
                    source: SubtitleSource::Embedded,
                    forced: stream.forced,
                    is_default: stream.is_default,
                    hearing_impaired: stream.hearing_impaired,
                    track_index: Some(stream.track_index),
                    file_path: None,
                    converted_path: None,
                    provider: None,
                    provider_file_id: None,
                    created_at: now,
                    updated_at: now,
                },
            )
            .await?;
        }

        for sidecar in sidecars {
            let format = format_from_extension(&sidecar.extension);
            subtitle::insert_or_ignore(
                self.wa()?,
                &NewSubtitle {
                    media_item_id: item_id.clone(),
                    language: sidecar.language,
                    title: None,
                    format: format_label(format, Some(&sidecar.extension)),
                    source: SubtitleSource::External,
                    forced: sidecar.forced,
                    is_default: false,
                    hearing_impaired: false,
                    track_index: None,
                    file_path: Some(sidecar.path.to_string_lossy().into_owned()),
                    converted_path: None,
                    provider: None,
                    provider_file_id: None,
                    created_at: now,
                    updated_at: now,
                },
            )
            .await?;
        }

        let rows = subtitle::find_by_media_item_id(&self.pool, item_id.clone()).await?;
        self.spawn_warm(item_id, item.path.clone(), rows.clone());
        Ok(rows)
    }

    /// Resolve the servable WebVTT file for a subtitle track, extracting and
    /// converting on demand — both cached, so a second request reuses the
    /// files from the first.
    ///
    /// - Embedded track, not yet extracted → ffmpeg extracts to a standalone
    ///   native-format file under the cache dir (recorded in `file_path`).
    /// - SRT/ASS source → ffmpeg converts to WebVTT under the cache dir
    ///   (recorded in `converted_path`). Native-VTT sources skip conversion
    ///   entirely — ffmpeg is never invoked for them.
    /// - Unsupported formats (bitmap subs like `hdmv_pgs_subtitle`) are
    ///   listed at discovery but rejected here with
    ///   [`SubtitleServiceError::UnsupportedFormat`].
    ///   A `restriction` reports restricted items as not found. `viewer`/`is_admin`
    ///   enforce the grants model (see [`Self::list`]).
    pub async fn serve(
        &self,
        item_id: ItemId,
        track_id: SubtitleId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<ServedSubtitle, SubtitleServiceError> {
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &item.library_id)
                .await
                .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?
            {
                return Err(SubtitleServiceError::ItemNotFound(item_id.to_string()));
            }
        }
        if item.missing_since.is_some() {
            return Err(SubtitleServiceError::FileMissing(item_id.to_string()));
        }

        let track = subtitle::find_by_id_and_item(&self.pool, track_id.clone(), item_id.clone())
            .await?
            .ok_or_else(|| SubtitleServiceError::TrackNotFound(track_id.to_string()))?;

        let format = format_from_string(&track.format);
        if format == SubtitleFormat::Unsupported {
            return Err(SubtitleServiceError::UnsupportedFormat(track.format));
        }

        // Embedded tracks materialize directly to WebVTT in one ffmpeg pass.
        if track.source == SubtitleSource::Embedded {
            if let Some(cached) = &track.converted_path {
                return Ok(ServedSubtitle {
                    path: PathBuf::from(cached),
                });
            }
            // Serialize against the background warmer: without this, both can
            // write the same deterministic `.vtt` and the API may read a
            // half-written file.
            let _track_lock = self.acquire_track_lock(&track.id).await;
            if let Some(cached) =
                subtitle::find_by_id_and_item(&self.pool, track.id.clone(), item_id.clone())
                    .await?
                    .and_then(|fresh| fresh.converted_path)
            {
                return Ok(ServedSubtitle {
                    path: PathBuf::from(cached),
                });
            }
            let track_index = track.track_index.ok_or_else(|| {
                SubtitleServiceError::Internal(format!(
                    "embedded subtitle track {track_id} has no track index"
                ))
            })?;
            let output = self.convert_path(item_id.clone(), track.id.clone());
            self.create_cache_dir(item_id.clone()).await?;
            let _permit = self.acquire_job().await?;
            self.runner
                .extract_to_vtt(Path::new(&item.path), track_index, &output)
                .await?;
            subtitle::mark_converted(self.wa()?, track.id.clone(), &output.to_string_lossy())
                .await?;
            return Ok(ServedSubtitle { path: output });
        }

        // External / downloaded: the stored file is the source.
        let source = track.file_path.as_ref().map(PathBuf::from).ok_or_else(|| {
            SubtitleServiceError::Internal(format!("subtitle track {track_id} has no source file"))
        })?;
        if format == SubtitleFormat::Vtt {
            return Ok(ServedSubtitle { path: source });
        }
        match &track.converted_path {
            Some(cached) => Ok(ServedSubtitle {
                path: PathBuf::from(cached),
            }),
            None => {
                // Same per-track serialization as embedded: two concurrent
                // first-serves of one sidecar must not write the same `.vtt`.
                let _track_lock = self.acquire_track_lock(&track.id).await;
                if let Some(cached) =
                    subtitle::find_by_id_and_item(&self.pool, track.id.clone(), item_id.clone())
                        .await?
                        .and_then(|fresh| fresh.converted_path)
                {
                    return Ok(ServedSubtitle {
                        path: PathBuf::from(cached),
                    });
                }
                let output = self.convert_path(item_id.clone(), track.id.clone());
                self.create_cache_dir(item_id).await?;
                // Native text conversion first — no ffmpeg for SRT/ASS files.
                // The parse is CPU-bound; the file read is async, the convert
                // runs on the blocking pool.
                if matches!(format, SubtitleFormat::Srt | SubtitleFormat::Ass) {
                    if let Ok(text) = tokio::fs::read_to_string(&source).await {
                        let converted = tokio::task::spawn_blocking(move || {
                            mariner_subtitles::to_webvtt(format, &text)
                        })
                        .await
                        .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?;
                        if let Ok(vtt) = converted {
                            tokio::fs::write(&output, vtt)
                                .await
                                .map_err(|e| SubtitleServiceError::IoError(e.to_string()))?;
                            subtitle::mark_converted(
                                self.wa()?,
                                track.id.clone(),
                                &output.to_string_lossy(),
                            )
                            .await?;
                            return Ok(ServedSubtitle { path: output });
                        }
                    }
                }
                // Fallback: ffmpeg (container extraction / unusual sources).
                let _permit = self.acquire_job().await?;
                self.runner.convert_to_vtt(&source, &output).await?;
                subtitle::mark_converted(self.wa()?, track.id, &output.to_string_lossy()).await?;
                Ok(ServedSubtitle { path: output })
            }
        }
    }

    // ---------------------------------------------------------------------
    // Provider search / download
    // ---------------------------------------------------------------------

    /// Search the configured subtitle providers for an item.
    ///
    /// The query prefers authoritative remote ids (IMDb/TMDb from the
    /// `provider_ids` registry) and falls back to title/year. The file hash is
    /// not sent — it is a strict provider-side filter and starves results.
    /// Candidates are returned best-match first (download count desc).
    pub async fn search(
        &self,
        item_id: ItemId,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<Vec<mariner_providers::subtitles::SubtitleCandidate>, SubtitleServiceError> {
        let gateway = self
            .gateway
            .as_ref()
            .ok_or(SubtitleServiceError::DownloadDisabled)?;
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &item.library_id)
                .await
                .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?
            {
                return Err(SubtitleServiceError::ItemNotFound(item_id.to_string()));
            }
        }
        if item.missing_since.is_some() {
            return Err(SubtitleServiceError::FileMissing(item_id.to_string()));
        }

        let (imdb_id, tmdb_id) = self.remote_ids(&item_id).await;
        let mut query = mariner_providers::subtitles::SubtitleQuery {
            languages: self.download_languages.clone(),
            imdb_id,
            tmdb_id,
            ..Default::default()
        };
        if let Ok(Some(metadata)) =
            mariner_db::models::media_metadata::find_optional_by_media_item_id(
                &self.pool,
                item_id.clone(),
            )
            .await
        {
            query.title = Some(metadata.title.clone());
            query.year = metadata.year;
        }

        let mut candidates = gateway.search(&query).await?;
        candidates.sort_by_key(|c| std::cmp::Reverse(c.downloads.unwrap_or(-1)));
        Ok(candidates)
    }

    /// Resolve the item's IMDb/TMDb ids from the `provider_ids` registry
    /// (movies and episodes both carry them).
    async fn remote_ids(&self, item_id: &ItemId) -> (Option<String>, Option<String>) {
        use mariner_db::models::provider_id::{self, ProviderIdEntity};
        let id = item_id.to_string();
        let mut imdb = None;
        let mut tmdb = None;
        for entity in [ProviderIdEntity::Movie, ProviderIdEntity::Episode] {
            let Ok(rows) = provider_id::find_ids_for_entity(&self.pool, entity, &id).await else {
                continue;
            };
            for row in rows {
                match row.provider.as_str() {
                    "imdb" if imdb.is_none() => imdb = strip_imdb(&row.provider_key),
                    "tmdb" if tmdb.is_none() => tmdb = strip_tmdb(&row.provider_key),
                    _ => {}
                }
            }
        }
        (imdb, tmdb)
    }

    /// Download a candidate and store it as a `downloaded` track.
    pub async fn download(
        &self,
        item_id: ItemId,
        candidate: &mariner_providers::subtitles::SubtitleCandidate,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<Subtitle, SubtitleServiceError> {
        let gateway = self
            .gateway
            .as_ref()
            .ok_or(SubtitleServiceError::DownloadDisabled)?;
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &item.library_id)
                .await
                .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?
            {
                return Err(SubtitleServiceError::ItemNotFound(item_id.to_string()));
            }
        }
        if item.missing_since.is_some() {
            return Err(SubtitleServiceError::FileMissing(item_id.to_string()));
        }

        let bytes = gateway.download(candidate).await?;
        if bytes.is_empty() {
            return Err(SubtitleServiceError::DownloadFailed("empty payload".into()));
        }
        let format = sniff_format(&bytes);
        let ext = match format {
            SubtitleFormat::Srt => "srt",
            SubtitleFormat::Ass => "ass",
            SubtitleFormat::Vtt => "vtt",
            SubtitleFormat::Unsupported => {
                return Err(SubtitleServiceError::DownloadFailed(
                    "unrecognized subtitle format".into(),
                ))
            }
        };

        let safe_id = sanitize_download_id(&candidate.provider_file_id);
        let safe_provider = sanitize_download_id(&candidate.provider);
        self.create_cache_dir(item_id.clone()).await?;
        let output = self
            .cache_dir
            .join(item_id.to_string())
            .join(format!("downloaded-{safe_provider}-{safe_id}.{ext}"));
        tokio::fs::write(&output, &bytes)
            .await
            .map_err(|e| SubtitleServiceError::IoError(e.to_string()))?;

        let now = crate::util::now_secs()?;
        subtitle::insert_or_ignore(
            self.wa()?,
            &NewSubtitle {
                media_item_id: item_id.clone(),
                language: candidate.language.clone(),
                title: candidate
                    .release_name
                    .clone()
                    .or_else(|| candidate.title.clone()),
                format: format_label(format, None),
                source: SubtitleSource::Downloaded,
                forced: candidate.forced,
                is_default: false,
                hearing_impaired: candidate.hearing_impaired,
                track_index: None,
                file_path: Some(output.to_string_lossy().into_owned()),
                converted_path: None,
                provider: Some(candidate.provider.clone()),
                provider_file_id: Some(candidate.provider_file_id.clone()),
                created_at: now,
                updated_at: now,
            },
        )
        .await?;

        let rows = subtitle::find_by_media_item_id(&self.pool, item_id).await?;
        rows.into_iter()
            .find(|r| {
                r.provider.as_deref() == Some(candidate.provider.as_str())
                    && r.provider_file_id.as_deref() == Some(candidate.provider_file_id.as_str())
            })
            .ok_or_else(|| {
                SubtitleServiceError::Internal("downloaded subtitle row not found".into())
            })
    }

    /// Warm a bounded batch of embedded text tracks that lack a converted
    /// WebVTT file — the background pre-extraction pass. Returns the number of
    /// items queued.
    pub async fn warm_pending(&self, limit: i64) -> Result<usize, SubtitleServiceError> {
        if !self.pre_extract {
            return Ok(0);
        }
        let items = subtitle::find_items_with_unconverted_embedded(&self.pool, limit).await?;
        let count = items.len();
        for (item_id, path) in items {
            let rows = subtitle::find_by_media_item_id(&self.pool, item_id.clone()).await?;
            self.spawn_warm(item_id, path, rows);
        }
        Ok(count)
    }

    /// Fetch a provider candidate as WebVTT **without** storing it — the
    /// item-detail preview. SRT/ASS payloads are converted natively.
    pub async fn preview(
        &self,
        item_id: ItemId,
        candidate: &mariner_providers::subtitles::SubtitleCandidate,
        restriction: Option<&ContentRestriction>,
        viewer: Option<(&UserId, bool)>,
    ) -> Result<Vec<u8>, SubtitleServiceError> {
        let gateway = self
            .gateway
            .as_ref()
            .ok_or(SubtitleServiceError::DownloadDisabled)?;
        assert_item_viewable(&self.pool, restriction, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id.clone()).await?;
        if let Some((viewer, is_admin)) = viewer {
            if !access::can_access_library(&self.pool, is_admin, viewer, &item.library_id)
                .await
                .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?
            {
                return Err(SubtitleServiceError::ItemNotFound(item_id.to_string()));
            }
        }
        if item.missing_since.is_some() {
            return Err(SubtitleServiceError::FileMissing(item_id.to_string()));
        }

        let bytes = gateway.download(candidate).await?;
        if bytes.is_empty() {
            return Err(SubtitleServiceError::DownloadFailed("empty payload".into()));
        }
        let format = sniff_format(&bytes);
        match format {
            SubtitleFormat::Vtt => Ok(bytes),
            SubtitleFormat::Srt | SubtitleFormat::Ass => {
                // Decode + parse (potentially 10 MiB) off the async worker.
                tokio::task::spawn_blocking(move || {
                    let text = String::from_utf8_lossy(&bytes);
                    mariner_subtitles::to_webvtt(format, &text).map(String::into_bytes)
                })
                .await
                .map_err(|e| SubtitleServiceError::Internal(e.to_string()))?
                .map_err(|e| SubtitleServiceError::DownloadFailed(e.to_string()))
            }
            SubtitleFormat::Unsupported => Err(SubtitleServiceError::DownloadFailed(
                "unrecognized subtitle format".into(),
            )),
        }
    }

    // ---------------------------------------------------------------------
    // Private helpers
    // ---------------------------------------------------------------------

    /// Scan the media file's parent directory for sidecar subtitle files
    /// matching the media filename (exact stem or a language-suffixed stem).
    ///
    /// Unreadable directories and unreadable entries degrade to "no
    /// sidecars" (warned, never failed) — a sidecar scan must not break the
    /// whole listing.
    async fn discover_sidecars(media_path: &Path) -> Vec<DiscoveredSidecar> {
        let Some(dir) = media_path.parent() else {
            tracing::warn!(path = %media_path.display(), "media file has no parent directory — skipping sidecar discovery");
            return Vec::new();
        };
        let Some(media_stem) = media_path.file_stem().and_then(|s| s.to_str()) else {
            return Vec::new();
        };

        let mut entries = match tokio::fs::read_dir(dir).await {
            Ok(entries) => entries,
            Err(e) => {
                tracing::warn!(dir = %dir.display(), error = %e, "sidecar discovery: cannot read media directory");
                return Vec::new();
            }
        };

        let mut out = Vec::new();
        loop {
            let entry = match entries.next_entry().await {
                Ok(Some(entry)) => entry,
                Ok(None) => break,
                Err(e) => {
                    tracing::warn!(dir = %dir.display(), error = %e, "sidecar discovery: entry read failed");
                    break;
                }
            };
            let path = entry.path();
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let ext = ext.to_ascii_lowercase();
            if !matches!(ext.as_str(), "srt" | "ass" | "vtt") {
                continue;
            }
            if !path.is_file() {
                continue;
            }
            let Some(file_stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some((language, forced)) = match_sidecar_stem(media_stem, file_stem) else {
                continue;
            };
            out.push(DiscoveredSidecar {
                path,
                language,
                extension: ext,
                forced,
            });
        }

        // Deterministic listing order (read_dir order is filesystem-dependent).
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    /// Warm the WebVTT cache for embedded text tracks that lack a converted
    /// file, in the background. `list` runs before the player serves a track,
    /// so by the time the user picks one the cache is usually ready and the
    /// first play is a cache read instead of a full-file ffmpeg pass.
    ///
    /// Idempotent and cheap once warm: tracks with a `converted_path` are
    /// filtered out before the task is spawned. Bitmap/unsupported formats are
    /// skipped. Bounded by the same job semaphore as `serve`.
    fn spawn_warm(&self, item_id: ItemId, item_path: String, tracks: Vec<Subtitle>) {
        if !self.pre_extract {
            return;
        }
        let pending: Vec<(SubtitleId, i64, PathBuf)> = tracks
            .into_iter()
            .filter(|t| {
                t.source == SubtitleSource::Embedded
                    && t.converted_path.is_none()
                    && t.track_index.is_some()
                    && format_from_string(&t.format) != SubtitleFormat::Unsupported
            })
            .map(|t| {
                let path = self.convert_path(item_id.clone(), t.id.clone());
                (t.id, t.track_index.unwrap_or_default(), path)
            })
            .collect();
        if pending.is_empty() {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            for (track_id, track_index, output) in pending {
                // Serialize against `serve`: acquire the per-track lock and
                // re-check so a concurrent serve (or an earlier warm) that
                // already materialized the file is not overwritten.
                let _track_lock = this.acquire_track_lock(&track_id).await;
                if let Ok(Some(fresh)) =
                    subtitle::find_by_id_and_item(&this.pool, track_id.clone(), item_id.clone())
                        .await
                {
                    if fresh.converted_path.is_some() {
                        continue;
                    }
                }
                if this.create_cache_dir(item_id.clone()).await.is_err() {
                    continue;
                }
                let _permit = match this.acquire_job().await {
                    Ok(p) => p,
                    Err(_) => return,
                };
                if this
                    .runner
                    .extract_to_vtt(Path::new(&item_path), track_index, &output)
                    .await
                    .is_err()
                {
                    continue;
                }
                if let Ok(wa) = this.wa() {
                    let _ = subtitle::mark_converted(wa, track_id, &output.to_string_lossy()).await;
                }
            }
        });
    }

    /// The on-disk path for a converted WebVTT file:
    /// `{cache_dir}/{item_id}/{track_id}.vtt`.
    fn convert_path(&self, item_id: ItemId, track_id: SubtitleId) -> PathBuf {
        self.cache_dir
            .join(item_id.to_string())
            .join(format!("{track_id}.vtt"))
    }

    async fn create_cache_dir(&self, item_id: ItemId) -> Result<(), SubtitleServiceError> {
        tokio::fs::create_dir_all(self.cache_dir.join(item_id.to_string()))
            .await
            .map_err(|e| SubtitleServiceError::IoError(e.to_string()))
    }

    /// Acquire the per-item discovery lock for `item_id`.
    ///
    /// Entry-locking scheme: the outer std `Mutex` guards a `HashMap` of
    /// per-item tokio `Mutex`es. The outer lock is held only for the
    /// lookup/insert — never across an await — then the inner tokio lock is
    /// held across the whole discovery + insert. A poisoned outer lock is
    /// recovered via `into_inner` rather than panicking (no panics outside
    /// tests).
    ///
    /// Entries are never pruned: bounded by the number of items ever listed
    /// (one small mutex per item — acceptable for a home server), and
    /// pruning would reintroduce a remove-vs-new-entry race where a fresh
    /// caller could create a second lock while a discovery is in flight.
    async fn acquire_discovery_lock(&self, item_id: ItemId) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut map = self
                .discovery_locks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            map.entry(item_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        lock.lock_owned().await
    }

    /// Acquire the per-track materialization lock (serve vs background warm).
    async fn acquire_track_lock(&self, track_id: &SubtitleId) -> tokio::sync::MutexGuard<'_, ()> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        track_id.to_string().hash(&mut hasher);
        let index = (hasher.finish() as usize) % self.track_locks.len();
        self.track_locks[index].lock().await
    }

    async fn acquire_job(&self) -> Result<tokio::sync::OwnedSemaphorePermit, SubtitleServiceError> {
        self.semaphore
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| SubtitleServiceError::Internal("subtitle job semaphore closed".to_owned()))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use crate::{ItemId, SubtitleId};
    use mariner_db::models::library::LibraryType;
    use mariner_db::models::media_item::{self, NewMediaItem};
    use mariner_db::models::subtitle::{self, SubtitleSource};
    use mariner_media::subtitles::{
        ProbedSubtitleStream, RecordingSubtitleRunner, StubSubtitleRunner,
    };

    struct TestContext {
        #[allow(dead_code)]
        _db: test_support::TestDb,
        pool: sqlx::SqlitePool,
        handle: WriteActorHandle,
        cache: tempfile::TempDir,
        t: i64,
    }

    async fn setup() -> TestContext {
        let db = test_support::test_db().await;
        TestContext {
            pool: db.pool.clone(),
            handle: db.handle.clone(),
            cache: tempfile::tempdir().expect("tempdir"),
            t: test_support::now_secs(),
            _db: db,
        }
    }

    async fn insert_movie(ctx: &TestContext, suffix: &str) -> ItemId {
        let lib = test_support::seed_library(
            &ctx.handle,
            &format!("SubLib_{suffix}"),
            LibraryType::Movie,
            "",
        )
        .await;

        media_item::insert(
            &ctx.handle,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path(format!("/movies/{suffix}.mkv"))
                .size(1_000_000)
                .mtime(ctx.t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(ctx.t)
                .updated_at(ctx.t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert item")
        .id
    }

    /// Insert an item whose path points at a real file in a temp media dir.
    async fn insert_movie_with_dir(ctx: &TestContext, media_dir: &Path, filename: &str) -> ItemId {
        let path = media_dir.join(filename);
        std::fs::write(&path, b"dummy media").expect("write dummy media file");

        let lib = test_support::seed_library(
            &ctx.handle,
            &format!("SubDirLib_{}", filename),
            LibraryType::Movie,
            "",
        )
        .await;

        media_item::insert(
            &ctx.handle,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path(path.to_string_lossy().to_string())
                .size(11)
                .mtime(ctx.t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(ctx.t)
                .updated_at(ctx.t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert item")
        .id
    }

    fn service_with(ctx: &TestContext, runner: Arc<dyn SubtitleRunner>) -> SubtitleService {
        SubtitleService::with_runner_and_cache_dir(
            ctx.pool.clone(),
            runner,
            ctx.cache.path().to_path_buf(),
        )
        .with_write_actor(ctx.handle.clone())
        // Deterministic tests: background warming is exercised separately.
        .with_pre_extract(false)
    }

    // -------------------------------------------------------------------
    // Discovery
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn list_discovers_embedded_tracks_with_language_and_flags() {
        let ctx = setup().await;
        let runner = RecordingSubtitleRunner::with_embedded(vec![
            ProbedSubtitleStream {
                track_index: 1,
                codec: Some("subrip".to_owned()),
                language: Some("eng".to_owned()),
                forced: false,
                is_default: true,
                ..Default::default()
            },
            ProbedSubtitleStream {
                track_index: 2,
                codec: Some("ass".to_owned()),
                language: Some("fra".to_owned()),
                forced: true,
                is_default: false,
                ..Default::default()
            },
        ]);
        let service = service_with(&ctx, Arc::new(runner.clone()));
        let item_id = insert_movie(&ctx, "embedded").await;

        let rows = service.list(item_id, None, None).await.expect("list");

        assert_eq!(rows.len(), 2, "both embedded streams must be discovered");
        assert_eq!(rows[0].track_index, Some(1));
        assert_eq!(rows[0].language.as_deref(), Some("eng"));
        assert_eq!(rows[0].format, "srt");
        assert_eq!(rows[0].source, SubtitleSource::Embedded);
        assert!(rows[0].is_default);
        assert!(!rows[0].forced);
        assert_eq!(rows[1].track_index, Some(2));
        assert_eq!(rows[1].format, "ass");
        assert_eq!(rows[1].language.as_deref(), Some("fra"));
        assert!(rows[1].forced);
    }

    #[tokio::test]
    async fn list_discovers_sidecars_matching_common_filename_conventions() {
        let ctx = setup().await;
        let media_dir = tempfile::tempdir().expect("tempdir");
        let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "Movie.mkv").await;
        for f in [
            "Movie.srt",
            "Movie.en.srt",
            "Movie.fre.ass",
            "Movie.en.forced.vtt",
            "Movie.vtt",
            "Movie.xyz.srt",
        ] {
            std::fs::write(media_dir.path().join(f), b"cues").expect("write sidecar");
        }
        // A non-matching file must be ignored.
        std::fs::write(media_dir.path().join("Other.en.srt"), b"cues").expect("write other");

        let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
        let rows = service.list(item_id, None, None).await.expect("list");

        assert_eq!(rows.len(), 6, "only matching sidecars are discovered");
        let by_path = |suffix: &str| {
            rows.iter()
                .find(|r| r.file_path.as_deref().unwrap().ends_with(suffix))
                .expect("row exists")
        };

        // Exact stem — no language.
        assert_eq!(by_path("Movie.srt").language, None);
        assert_eq!(by_path("Movie.srt").format, "srt");
        assert_eq!(by_path("Movie.vtt").format, "vtt");
        assert_eq!(by_path("Movie.vtt").source, SubtitleSource::External);
        // Language suffixes.
        assert_eq!(by_path("Movie.en.srt").language.as_deref(), Some("en"));
        assert_eq!(by_path("Movie.fre.ass").language.as_deref(), Some("fre"));
        assert_eq!(by_path("Movie.fre.ass").format, "ass");
        // Forced suffix on a sidecar.
        let forced = by_path("Movie.en.forced.vtt");
        assert_eq!(forced.language.as_deref(), Some("en"));
        assert!(forced.forced);
        // Unrecognized suffix — stored with unknown language, not an error.
        assert_eq!(by_path("Movie.xyz.srt").language, None);
    }

    #[tokio::test]
    async fn list_unrecognized_sidecar_suffix_stores_unknown_language_without_erroring() {
        let ctx = setup().await;
        let media_dir = tempfile::tempdir().expect("tempdir");
        let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "Unknown.mkv").await;
        std::fs::write(media_dir.path().join("Unknown.qxx.srt"), b"cues").expect("write sidecar");

        let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
        let rows = service
            .list(item_id, None, None)
            .await
            .expect("list must not error");

        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].language, None,
            "unknown suffix → unknown language, never guessed"
        );
    }

    #[tokio::test]
    async fn list_is_idempotent_and_does_not_rediscover() {
        let ctx = setup().await;
        let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
            track_index: 1,
            codec: Some("webvtt".to_owned()),
            language: Some("eng".to_owned()),
            forced: false,
            is_default: true,
            ..Default::default()
        }]);
        let service = service_with(&ctx, Arc::new(runner.clone()));
        let item_id = insert_movie(&ctx, "idem").await;

        let first = service
            .list(item_id.clone(), None, None)
            .await
            .expect("first list");
        let second = service
            .list(item_id, None, None)
            .await
            .expect("second list");

        assert_eq!(first.len(), 1);
        assert_eq!(second.len(), 1, "second list must not duplicate rows");
        assert_eq!(second[0].id, first[0].id);
        assert_eq!(
            runner.discover_calls(),
            1,
            "discovery must run exactly once"
        );
    }

    #[tokio::test]
    async fn concurrent_list_calls_run_discovery_once() {
        // Regression test for the check-then-act race in `list`: without the
        // per-item discovery lock, N concurrent first requests would all see
        // "no rows" and each spawn ffprobe. The delayed discovery widens the
        // race window so the lock is genuinely contended.
        let ctx = setup().await;
        let runner = RecordingSubtitleRunner::with_delayed_discovery(
            vec![ProbedSubtitleStream {
                track_index: 1,
                codec: Some("subrip".to_owned()),
                language: Some("eng".to_owned()),
                forced: false,
                is_default: true,
                ..Default::default()
            }],
            std::time::Duration::from_millis(100),
        );
        let service = service_with(&ctx, Arc::new(runner.clone()));
        let item_id = insert_movie(&ctx, "concurrent").await;

        let (r1, r2, r3, r4, r5) = tokio::join!(
            service.list(item_id.clone(), None, None),
            service.list(item_id.clone(), None, None),
            service.list(item_id.clone(), None, None),
            service.list(item_id.clone(), None, None),
            service.list(item_id, None, None),
        );
        for result in [r1, r2, r3, r4, r5] {
            assert_eq!(result.expect("list").len(), 1, "all calls return the rows");
        }
        assert_eq!(
            runner.discover_calls(),
            1,
            "concurrent first requests must run discovery exactly once"
        );
    }

    #[tokio::test]
    async fn list_rejects_missing_item() {
        let ctx = setup().await;
        let service = service_with(&ctx, Arc::new(StubSubtitleRunner));

        let err = service
            .list(ItemId::new(), None, None)
            .await
            .expect_err("must fail");
        assert!(matches!(err, SubtitleServiceError::ItemNotFound(_)));
    }

    #[tokio::test]
    async fn list_degrades_to_sidecars_when_embedded_discovery_fails() {
        let ctx = setup().await;
        let media_dir = tempfile::tempdir().expect("tempdir");
        let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "Degrade.mkv").await;
        std::fs::write(media_dir.path().join("Degrade.srt"), b"cues").expect("write sidecar");

        struct FailingRunner;
        #[async_trait::async_trait]
        impl SubtitleRunner for FailingRunner {
            async fn discover_embedded(
                &self,
                _input: &Path,
            ) -> Result<Vec<ProbedSubtitleStream>, SubtitleError> {
                Err(SubtitleError::FfprobeNotFound("ffprobe".to_owned()))
            }
            async fn extract(
                &self,
                _input: &Path,
                _track_index: i64,
                _format: SubtitleFormat,
                _output: &Path,
            ) -> Result<(), SubtitleError> {
                unreachable!()
            }
            async fn extract_to_vtt(
                &self,
                _input: &Path,
                _track_index: i64,
                _output: &Path,
            ) -> Result<(), SubtitleError> {
                unreachable!()
            }
            async fn convert_to_vtt(
                &self,
                _input: &Path,
                _output: &Path,
            ) -> Result<(), SubtitleError> {
                unreachable!()
            }
        }

        let service = service_with(&ctx, Arc::new(FailingRunner));
        let rows = service
            .list(item_id, None, None)
            .await
            .expect("list must not fail");
        assert_eq!(rows.len(), 1, "sidecar must still be discovered");
        assert_eq!(rows[0].source, SubtitleSource::External);
    }

    // -------------------------------------------------------------------
    // Serving
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn serve_external_vtt_serves_source_without_invoking_ffmpeg() {
        let ctx = setup().await;
        let media_dir = tempfile::tempdir().expect("tempdir");
        let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "VttOnly.mkv").await;
        std::fs::write(media_dir.path().join("VttOnly.vtt"), b"WEBVTT\n\ncue").expect("write");

        let runner = RecordingSubtitleRunner::default();
        let service = service_with(&ctx, Arc::new(runner.clone()));
        let rows = service
            .list(item_id.clone(), None, None)
            .await
            .expect("list");
        let track = rows.iter().find(|r| r.format == "vtt").expect("vtt track");

        let served = service
            .serve(item_id, track.id.clone(), None, None)
            .await
            .expect("serve");

        assert_eq!(
            served.path,
            PathBuf::from(track.file_path.as_deref().expect("sidecar path"))
        );
        assert_eq!(runner.extract_calls(), 0);
        assert_eq!(
            runner.convert_calls(),
            0,
            "native VTT must not invoke ffmpeg"
        );
    }

    #[tokio::test]
    async fn serve_srt_sidecar_converts_once_and_caches() {
        let ctx = setup().await;
        let media_dir = tempfile::tempdir().expect("tempdir");
        let item_id = insert_movie_with_dir(&ctx, media_dir.path(), "SrtSide.mkv").await;
        let srt = media_dir.path().join("SrtSide.en.srt");
        std::fs::write(&srt, b"1\n00:00:01,000 --> 00:00:03,000\nHello world\n\n").expect("write");

        let runner = RecordingSubtitleRunner::default();
        let service = service_with(&ctx, Arc::new(runner.clone()));
        let rows = service
            .list(item_id.clone(), None, None)
            .await
            .expect("list");
        let track = rows.iter().find(|r| r.format == "srt").expect("srt track");

        let first = service
            .serve(item_id.clone(), track.id.clone(), None, None)
            .await
            .expect("first serve");
        let first_bytes = std::fs::read(&first.path).expect("read converted file");
        assert!(String::from_utf8_lossy(&first_bytes).contains("Hello world"));
        assert_eq!(
            runner.convert_calls(),
            0,
            "an SRT sidecar is converted natively — ffmpeg is not invoked"
        );

        let second = service
            .serve(item_id, track.id.clone(), None, None)
            .await
            .expect("second serve");
        assert_eq!(second.path, first.path, "cached conversion must be reused");
        assert_eq!(
            runner.convert_calls(),
            0,
            "converted track must not be re-converted on a second request"
        );
    }

    #[tokio::test]
    async fn serve_embedded_track_extracts_once_then_serves() {
        let ctx = setup().await;
        let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
            track_index: 1,
            codec: Some("subrip".to_owned()),
            language: Some("eng".to_owned()),
            forced: false,
            is_default: true,
            ..Default::default()
        }]);
        let service = service_with(&ctx, Arc::new(runner.clone()));
        let item_id = insert_movie(&ctx, "embedded_serve").await;

        let rows = service
            .list(item_id.clone(), None, None)
            .await
            .expect("list");
        let track = &rows[0];

        let first = service
            .serve(item_id.clone(), track.id.clone(), None, None)
            .await
            .expect("first serve");
        assert_eq!(
            runner.extract_to_vtt_calls(),
            1,
            "embedded track is materialized in one extract_to_vtt pass"
        );
        assert_eq!(
            runner.convert_calls(),
            0,
            "the single-pass path must not run a separate conversion"
        );
        assert!(first.path.to_string_lossy().ends_with(".vtt"));

        let second = service
            .serve(item_id.clone(), track.id.clone(), None, None)
            .await
            .expect("second serve");
        assert_eq!(second.path, first.path);
        assert_eq!(
            runner.extract_to_vtt_calls(),
            1,
            "materialization must be skipped for an already-converted track"
        );

        // The row now records the converted WebVTT cache path.
        let rows = service.list(item_id, None, None).await.expect("list");
        assert!(
            rows[0].converted_path.is_some(),
            "converted path must be recorded"
        );
    }

    #[tokio::test]
    async fn pre_extract_warms_embedded_text_tracks_in_the_background() {
        let ctx = setup().await;
        let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
            track_index: 1,
            codec: Some("subrip".to_owned()),
            language: Some("eng".to_owned()),
            forced: false,
            is_default: true,
            ..Default::default()
        }]);
        let service = SubtitleService::with_runner_and_cache_dir(
            ctx.pool.clone(),
            Arc::new(runner.clone()),
            ctx.cache.path().to_path_buf(),
        )
        .with_write_actor(ctx.handle.clone())
        .with_pre_extract(true);
        let item_id = insert_movie(&ctx, "warm").await;

        service
            .list(item_id.clone(), None, None)
            .await
            .expect("list");

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let rows = subtitle::find_by_media_item_id(&ctx.pool, item_id.clone())
                .await
                .expect("rows");
            if rows.iter().any(|r| r.converted_path.is_some()) {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("pre-extract did not warm the embedded track in time");
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(
            runner.extract_to_vtt_calls(),
            1,
            "the warm task must materialize the embedded track once"
        );
    }

    #[tokio::test]
    async fn warm_pending_materializes_unconverted_embedded_rows() {
        let ctx = setup().await;
        let runner = RecordingSubtitleRunner::default();
        let service = SubtitleService::with_runner_and_cache_dir(
            ctx.pool.clone(),
            Arc::new(runner.clone()),
            ctx.cache.path().to_path_buf(),
        )
        .with_write_actor(ctx.handle.clone())
        .with_pre_extract(true);
        let item_id = insert_movie(&ctx, "warm_pending").await;

        subtitle::insert_or_ignore(
            &ctx.handle,
            &NewSubtitle {
                media_item_id: item_id.clone(),
                language: Some("eng".to_owned()),
                title: None,
                format: "srt".to_owned(),
                source: SubtitleSource::Embedded,
                forced: false,
                is_default: false,
                hearing_impaired: false,
                track_index: Some(1),
                file_path: None,
                converted_path: None,
                provider: None,
                provider_file_id: None,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await
        .expect("seed embedded row");

        let queued = service.warm_pending(10).await.expect("warm_pending");
        assert_eq!(queued, 1, "one item queued");

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let rows = subtitle::find_by_media_item_id(&ctx.pool, item_id.clone())
                .await
                .expect("rows");
            if rows.iter().any(|r| r.converted_path.is_some()) {
                break;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("warm_pending did not materialize in time");
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(runner.extract_to_vtt_calls(), 1);
    }

    #[tokio::test]
    async fn concurrent_serve_of_one_embedded_track_materializes_once() {
        let ctx = setup().await;
        let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
            track_index: 1,
            codec: Some("subrip".to_owned()),
            language: Some("eng".to_owned()),
            forced: false,
            is_default: true,
            ..Default::default()
        }]);
        let service = service_with(&ctx, Arc::new(runner.clone()));
        let item_id = insert_movie(&ctx, "conc_serve").await;
        let rows = service
            .list(item_id.clone(), None, None)
            .await
            .expect("list");
        let track_id = rows[0].id.clone();

        let (a, b) = tokio::join!(
            service.serve(item_id.clone(), track_id.clone(), None, None),
            service.serve(item_id.clone(), track_id.clone(), None, None),
        );
        let a = a.expect("serve a");
        let b = b.expect("serve b");
        assert_eq!(a.path, b.path, "both serves return the same cache file");
        assert_eq!(
            runner.extract_to_vtt_calls(),
            1,
            "the per-track lock must serialize materialization to one pass"
        );
    }

    #[tokio::test]
    async fn serve_embedded_webvtt_extracts_but_never_converts() {
        let ctx = setup().await;
        let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
            track_index: 1,
            codec: Some("webvtt".to_owned()),
            language: Some("eng".to_owned()),
            forced: false,
            is_default: true,
            ..Default::default()
        }]);
        let service = service_with(&ctx, Arc::new(runner.clone()));
        let item_id = insert_movie(&ctx, "embedded_vtt").await;

        let rows = service
            .list(item_id.clone(), None, None)
            .await
            .expect("list");
        let track = &rows[0];
        assert_eq!(track.format, "vtt");

        let served = service
            .serve(item_id, track.id.clone(), None, None)
            .await
            .expect("serve");

        assert_eq!(
            runner.extract_to_vtt_calls(),
            1,
            "embedded webvtt is materialized in one pass"
        );
        assert_eq!(
            runner.convert_calls(),
            0,
            "native VTT must not be converted"
        );
        assert!(served.path.to_string_lossy().ends_with(".vtt"));
    }

    #[tokio::test]
    async fn serve_unsupported_format_returns_named_error_without_extraction() {
        let ctx = setup().await;
        let runner = RecordingSubtitleRunner::with_embedded(vec![ProbedSubtitleStream {
            track_index: 1,
            codec: Some("hdmv_pgs_subtitle".to_owned()),
            language: Some("eng".to_owned()),
            forced: false,
            is_default: false,
            ..Default::default()
        }]);
        let service = service_with(&ctx, Arc::new(runner.clone()));
        let item_id = insert_movie(&ctx, "pgs").await;

        let rows = service
            .list(item_id.clone(), None, None)
            .await
            .expect("list");
        assert_eq!(
            rows[0].format, "hdmv_pgs_subtitle",
            "unsupported codec is listed as-is"
        );

        let err = service
            .serve(item_id, rows[0].id.clone(), None, None)
            .await
            .expect_err("serve must fail");
        assert!(matches!(err, SubtitleServiceError::UnsupportedFormat(_)));
        assert_eq!(
            runner.extract_calls(),
            0,
            "no point extracting a bitmap track"
        );
    }

    #[tokio::test]
    async fn serve_rejects_track_belonging_to_another_item() {
        let ctx = setup().await;
        let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
        let item_a = insert_movie(&ctx, "own_a").await;
        let item_b = insert_movie(&ctx, "own_b").await;

        // Seed a track row directly (list would need a real file path).
        let t = ctx.t;
        subtitle::insert_or_ignore(
            &ctx.handle,
            &NewSubtitle {
                media_item_id: item_a.clone(),
                language: None,
                title: None,
                format: "vtt".to_owned(),
                source: SubtitleSource::External,
                forced: false,
                is_default: false,
                hearing_impaired: false,
                track_index: None,
                file_path: Some("/tmp/whatever.vtt".to_owned()),
                converted_path: None,
                provider: None,
                provider_file_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert track");
        let rows = subtitle::find_by_media_item_id(&ctx.pool, item_a)
            .await
            .expect("rows");
        let track_id = rows[0].id.clone();

        let err = service
            .serve(item_b, track_id, None, None)
            .await
            .expect_err("must fail");
        assert!(matches!(err, SubtitleServiceError::TrackNotFound(_)));
    }

    #[tokio::test]
    async fn serve_rejects_unknown_track() {
        let ctx = setup().await;
        let service = service_with(&ctx, Arc::new(StubSubtitleRunner));
        let item_id = insert_movie(&ctx, "unknown_track").await;

        let err = service
            .serve(item_id, SubtitleId::new(), None, None)
            .await
            .expect_err("must fail");
        assert!(matches!(err, SubtitleServiceError::TrackNotFound(_)));
    }

    #[tokio::test]
    async fn serve_rejects_missing_item() {
        let ctx = setup().await;
        let service = service_with(&ctx, Arc::new(StubSubtitleRunner));

        let err = service
            .serve(ItemId::new(), SubtitleId::new(), None, None)
            .await
            .expect_err("must fail");
        assert!(matches!(err, SubtitleServiceError::ItemNotFound(_)));
    }
}
