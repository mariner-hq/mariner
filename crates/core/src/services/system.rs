//! System service — admin-facing server introspection.
//!
//! One business capability: reporting on the server's identity, health
//! counters, and storage footprint. Every number comes from real state
//! (config, DB queries, filesystem probes) — nothing is fabricated.

use crate::config::find_setting_def;
use crate::config_store::ConfigStore;
use crate::domain::LibraryId;
use crate::models::{download, library, media_item, media_metadata, session, tv_show, user};
use crate::services::ServiceError;
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// OIDC status as exposed to admins — identity and provisioning flag only,
/// never the client secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OidcStatus {
    pub issuer_url: Option<String>,
    pub auto_provision: bool,
}

/// Aggregate counters for the admin overview dashboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemCounts {
    pub libraries: i64,
    pub items: i64,
    pub missing_items: i64,
    pub shows: i64,
    /// Present items in movie-type libraries.
    pub movies: i64,
    pub users: i64,
    pub active_sessions: i64,
    pub active_downloads: i64,
    pub total_media_bytes: i64,
    /// Present non-episode items with no provider-metadata row, plus TV shows
    /// missing enrichment (whole-show count — episodes roll up).
    pub missing_metadata: i64,
    pub needs_review: i64,
    /// Non-episode items stuck with a filename-title fallback
    /// (`provider = 'fallback'`), plus TV shows with a fallback episode.
    /// Failed enrichment leaves a bare-title row; admins can re-match these
    /// at the item or whole-show level.
    pub fallback_items: i64,
}

/// Per-library storage footprint for the admin storage page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryStorage {
    pub library_id: LibraryId,
    pub name: String,
    pub item_count: i64,
    pub present_bytes: i64,
    pub missing_count: i64,
    /// The library's type (`movie`/`tv`/`music`/`other`) — lets the overview
    /// group storage by media type.
    pub library_type: String,
}

/// Media-library health snapshot for the admin dashboard: true bucket totals
/// plus the capped row lists the UI renders. Computed from real state on
/// demand; nothing is stored.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaHealth {
    /// Total missing items (uncapped).
    pub missing_total: i64,
    /// Total non-episode needs-review items (uncapped) — TV episodes roll up
    /// into their show and are not counted here.
    pub needs_review_total: i64,
    /// Newest missing items (capped at the admin UI's row limit).
    pub missing_rows: Vec<media_item::HealthItem>,
    /// Newest non-episode needs-review items (capped).
    pub needs_review_rows: Vec<media_item::HealthItem>,
    /// TV shows with any episode flagged needs-review (uncapped).
    pub needs_review_show_total: i64,
    /// Newest TV shows flagged needs-review (capped).
    pub needs_review_show_rows: Vec<tv_show::ShowHealthItem>,
    /// Present items with no metadata row (uncapped count), episodes excluded.
    pub item_meta_total: i64,
    /// Items stuck with a filename-title fallback (`provider = 'fallback'`),
    /// uncapped, episodes excluded.
    pub fallback_total: i64,
    /// Newest fallback items (capped at the admin UI's row limit), episodes
    /// excluded.
    pub fallback_rows: Vec<media_item::HealthItem>,
    /// TV shows with any episode stuck with a fallback row (uncapped).
    pub fallback_show_total: i64,
    /// Newest TV shows with a fallback episode (capped).
    pub fallback_show_rows: Vec<tv_show::ShowHealthItem>,
    /// TV shows missing enrichment (uncapped count). Season + episode
    /// incompleteness roll up into the show, so the admin manages TV at the
    /// show level.
    pub show_meta_total: i64,
    /// Newest present items missing metadata (capped), episodes excluded.
    pub item_meta_rows: Vec<media_item::HealthItem>,
    /// Newest TV shows missing enrichment (capped).
    pub show_meta_rows: Vec<tv_show::ShowHealthItem>,
    /// Every configured library, for the per-library pipeline status list.
    pub libraries: Vec<library::Library>,
}

/// A server-owned cache directory whose size is reportable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheDir {
    pub name: &'static str,
    pub path: PathBuf,
}

/// The server-owned directories the storage report measures — one cohesive
/// parameter object for [`SystemService::new`] (ADR-020).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageDirs {
    /// Parent of the main DB file — the disk-usage target.
    pub data_dir: PathBuf,
    pub downloads_cache_dir: PathBuf,
    pub subtitles_cache_dir: PathBuf,
    pub hls_cache_dir: PathBuf,
    pub trickplay_cache_dir: PathBuf,
}

impl StorageDirs {
    pub fn new(
        data_dir: PathBuf,
        downloads_cache_dir: PathBuf,
        subtitles_cache_dir: PathBuf,
        hls_cache_dir: PathBuf,
        trickplay_cache_dir: PathBuf,
    ) -> Self {
        StorageDirs {
            data_dir,
            downloads_cache_dir,
            subtitles_cache_dir,
            hls_cache_dir,
            trickplay_cache_dir,
        }
    }
}

/// Server introspection: version, uptime, counts, storage, OIDC status.
///
/// The filesystem probes (`crate::system::{disk_usage, dir_size}`) are
/// blocking — API handlers must run them inside `spawn_blocking` (ADR-016);
/// this service only supplies the paths and the async DB halves.
#[derive(Debug, Clone)]
pub struct SystemService {
    pool: SqlitePool,
    server_name: String,
    dirs: StorageDirs,
    oidc: Option<OidcStatus>,
    started_at: Instant,
    /// Runtime config store — when present, the hot `server.name` override is
    /// read for every info response.
    config_store: Option<Arc<ConfigStore>>,
}

impl SystemService {
    pub fn new(
        pool: SqlitePool,
        server_name: String,
        dirs: StorageDirs,
        oidc: Option<OidcStatus>,
        started_at: Instant,
    ) -> Self {
        Self {
            pool,
            server_name,
            dirs,
            oidc,
            started_at,
            config_store: None,
        }
    }

    /// Attach the runtime config store — enables the hot `server.name`
    /// override. Called from the binary crate.
    pub fn with_config_store(mut self, store: Arc<ConfigStore>) -> Self {
        self.config_store = Some(store);
        self
    }

    /// The compiled crate version.
    pub fn version() -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    /// The configured server display name (hot: reads the runtime store).
    pub fn server_name(&self) -> String {
        if let Some(store) = &self.config_store {
            if let Some(def) = find_setting_def("server.name") {
                if let Some(name) = store.get(def).as_str() {
                    return name.to_owned();
                }
            }
        }
        self.server_name.clone()
    }

    /// Seconds since the server process started.
    pub fn uptime_seconds(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    /// OIDC status (identity + auto-provision only — no secrets).
    pub fn oidc_status(&self) -> Option<&OidcStatus> {
        self.oidc.as_ref()
    }

    /// The data directory (parent of the main DB file) — disk-usage target.
    pub fn data_dir(&self) -> &Path {
        &self.dirs.data_dir
    }

    /// The four reportable cache directories.
    pub fn cache_dirs(&self) -> Vec<CacheDir> {
        vec![
            CacheDir {
                name: "downloads",
                path: self.dirs.downloads_cache_dir.clone(),
            },
            CacheDir {
                name: "subtitles",
                path: self.dirs.subtitles_cache_dir.clone(),
            },
            CacheDir {
                name: "hls",
                path: self.dirs.hls_cache_dir.clone(),
            },
            CacheDir {
                name: "trickplay",
                path: self.dirs.trickplay_cache_dir.clone(),
            },
        ]
    }

    /// The aggregate counters — all reads are independent, so they run
    /// concurrently (one pool round trip instead of nine).
    pub async fn counts(&self) -> Result<SystemCounts, ServiceError> {
        let (
            libraries,
            items,
            missing_items,
            shows,
            movies,
            users,
            active_sessions,
            active_downloads,
            total_media_bytes,
            missing_metadata,
            missing_metadata_shows,
            needs_review,
            needs_review_shows,
            fallback_items,
            fallback_shows,
        ) = tokio::join!(
            library::count(&self.pool),
            media_item::count_present(&self.pool),
            media_item::count_missing(&self.pool),
            tv_show::count(&self.pool),
            media_item::count_movies(&self.pool),
            user::count(&self.pool),
            session::count_active(&self.pool),
            async {
                let now = crate::util::now_secs()?;
                download::count_active(&self.pool, now).await
            },
            media_item::sum_present_size(&self.pool),
            media_item::count_missing_metadata(&self.pool),
            tv_show::count_missing_metadata(&self.pool),
            media_metadata::count_needs_review(&self.pool),
            tv_show::count_needs_review_shows(&self.pool),
            media_metadata::count_fallback_metadata(&self.pool),
            tv_show::count_fallback_shows(&self.pool),
        );
        Ok(SystemCounts {
            libraries: libraries?,
            items: items?,
            missing_items: missing_items?,
            shows: shows?,
            movies: movies?,
            users: users?,
            active_sessions: active_sessions?,
            active_downloads: active_downloads?,
            total_media_bytes: total_media_bytes?,
            // Non-episode media items + whole TV shows, so a show never counts
            // once per episode in these tiles.
            missing_metadata: missing_metadata? + missing_metadata_shows?,
            needs_review: needs_review? + needs_review_shows?,
            fallback_items: fallback_items? + fallback_shows?,
        })
    }

    /// Per-library storage footprint (DB half — the fs probes are the
    /// handler's `spawn_blocking` job).
    pub async fn library_storage(&self) -> Result<Vec<LibraryStorage>, ServiceError> {
        let libraries = library::find_all(&self.pool).await?;
        let by_library = media_item::size_by_library(&self.pool).await?;

        Ok(libraries
            .into_iter()
            .map(|lib| {
                let (item_count, present_bytes, missing_count) =
                    by_library.get(&lib.id).copied().unwrap_or((0, 0, 0));
                LibraryStorage {
                    library_id: lib.id,
                    name: lib.name,
                    item_count,
                    present_bytes,
                    missing_count,
                    library_type: lib.r#type.as_str().to_owned(),
                }
            })
            .collect())
    }

    /// Media-library health snapshot for the admin dashboard — true bucket
    /// totals plus the capped row lists the UI renders. All reads are
    /// independent, so they run concurrently (one pool round trip).
    pub async fn media_health(&self) -> Result<MediaHealth, ServiceError> {
        let (
            missing_total,
            needs_review_total,
            needs_review_show_total,
            missing_rows,
            needs_review_rows,
            needs_review_show_rows,
            item_meta_total,
            show_meta_total,
            item_meta_rows,
            show_meta_rows,
            fallback_total,
            fallback_show_total,
            fallback_rows,
            fallback_show_rows,
            libraries,
        ) = tokio::join!(
            media_item::count_missing(&self.pool),
            media_metadata::count_needs_review(&self.pool),
            tv_show::count_needs_review_shows(&self.pool),
            media_item::find_missing(&self.pool, 50),
            media_item::find_needs_review(&self.pool, 50),
            tv_show::find_needs_review_shows(&self.pool, 50),
            media_item::count_missing_metadata(&self.pool),
            tv_show::count_missing_metadata(&self.pool),
            media_item::find_missing_metadata(&self.pool, 50),
            tv_show::find_missing_metadata(&self.pool, 50),
            media_metadata::count_fallback_metadata(&self.pool),
            tv_show::count_fallback_shows(&self.pool),
            media_item::find_fallback_metadata(&self.pool, 50),
            tv_show::find_fallback_shows(&self.pool, 50),
            library::find_all(&self.pool),
        );
        Ok(MediaHealth {
            missing_total: missing_total?,
            needs_review_total: needs_review_total?,
            needs_review_show_total: needs_review_show_total?,
            missing_rows: missing_rows?,
            needs_review_rows: needs_review_rows?,
            needs_review_show_rows: needs_review_show_rows?,
            item_meta_total: item_meta_total?,
            show_meta_total: show_meta_total?,
            item_meta_rows: item_meta_rows?,
            show_meta_rows: show_meta_rows?,
            fallback_total: fallback_total?,
            fallback_show_total: fallback_show_total?,
            fallback_rows: fallback_rows?,
            fallback_show_rows: fallback_show_rows?,
            libraries: libraries?,
        })
    }

    /// Probable duplicate files (same size + duration), grouped — the admin
    /// duplicates report.
    pub async fn duplicate_groups(
        &self,
        max_groups: i64,
        max_items_per_group: i64,
    ) -> Result<Vec<(media_item::DuplicateGroup, Vec<media_item::DuplicateItem>)>, ServiceError>
    {
        Ok(media_item::find_duplicate_groups(&self.pool, max_groups, max_items_per_group).await?)
    }
}
