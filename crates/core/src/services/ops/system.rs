//! System service — admin-facing server introspection.
//!
//! One business capability: reporting on the server's identity, health
//! counters, and storage footprint. Every number comes from real state
//! (config, DB queries, filesystem probes) — nothing is fabricated.

use crate::config::find_setting_def;
use crate::config_store::ConfigStore;
use crate::services::ServiceError;
use crate::LibraryId;
use mariner_db::models::{download, library, media_item, media_metadata, session, tv_show, user};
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
    /// Present MOVIE-library items needing a metadata match — the unified
    /// needs-review union (flagged for review, on a filename fallback, or
    /// never enriched). TV-library standalone files never count here — they
    /// roll up into their parent show.
    pub needs_review_movies: i64,
    /// TV shows needing enrichment — no poster, or any present episode
    /// lacking real metadata (whole-show count; episodes roll up).
    pub needs_review_shows: i64,
}

/// Which needs-review column a page request targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeedsReviewKind {
    Movie,
    Tv,
}

/// One page of the unified needs-review list — the health page's Movies / TV
/// Shows columns. Exactly one of `items` / `shows` is populated, matching
/// [`NeedsReviewKind`]; `orphan_extras` is TV-only (standalone TV files with
/// no parent show to attribute to).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedsReviewPage {
    /// True bucket total across ALL pages.
    pub total: i64,
    /// Movie-kind rows (each carries its bucket `reason`).
    pub items: Vec<media_item::HealthItem>,
    /// TV-kind rows (reason folded; `unassigned_extras` per show).
    pub shows: Vec<tv_show::ShowHealthItem>,
    /// TV-kind: standalone TV files whose folder matched no show. Info only —
    /// not a needs-review count.
    pub orphan_extras: i64,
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
/// parameter object for [`SystemService::new`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageDirs {
    /// Parent of the main DB file — the disk-usage target.
    pub data_dir: PathBuf,
    pub downloads_cache_dir: PathBuf,
    pub subtitles_cache_dir: PathBuf,
    pub hls_cache_dir: PathBuf,
    pub trickplay_cache_dir: PathBuf,
    pub remux_cache_dir: PathBuf,
}

impl StorageDirs {
    pub fn new(
        data_dir: PathBuf,
        downloads_cache_dir: PathBuf,
        subtitles_cache_dir: PathBuf,
        hls_cache_dir: PathBuf,
        trickplay_cache_dir: PathBuf,
        remux_cache_dir: PathBuf,
    ) -> Self {
        StorageDirs {
            data_dir,
            downloads_cache_dir,
            subtitles_cache_dir,
            hls_cache_dir,
            trickplay_cache_dir,
            remux_cache_dir,
        }
    }
}

/// Server introspection: version, uptime, counts, storage, OIDC status.
///
/// The filesystem probes (`crate::system::{disk_usage, dir_size}`) are
/// blocking — API handlers must run them inside `spawn_blocking`;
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

    /// The five reportable cache directories.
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
            CacheDir {
                name: "remux",
                path: self.dirs.remux_cache_dir.clone(),
            },
        ]
    }

    /// The aggregate counters.
    ///
    /// These reads are sequential on purpose: running eleven independent
    /// queries concurrently would check out the whole read pool for one admin
    /// page and starve every other request. Each query is an indexed count, so
    /// the serial cost is small and the pool stays available.
    pub async fn counts(&self) -> Result<SystemCounts, ServiceError> {
        let libraries = library::count(&self.pool).await?;
        let items = media_item::count_present(&self.pool).await?;
        let missing_items = media_item::count_missing(&self.pool).await?;
        let shows = tv_show::count(&self.pool).await?;
        let movies = media_item::count_movies(&self.pool).await?;
        let users = user::count(&self.pool).await?;
        let active_sessions = session::count_active(&self.pool).await?;
        let now = crate::util::now_secs()?;
        let active_downloads = download::count_active(&self.pool, now).await?;
        let total_media_bytes = media_item::sum_present_size(&self.pool).await?;
        let needs_review_movies = media_item::count_needs_review_movies(&self.pool).await?;
        let needs_review_shows = tv_show::count_missing_metadata(&self.pool).await?;

        Ok(SystemCounts {
            libraries,
            items,
            missing_items,
            shows,
            movies,
            users,
            active_sessions,
            active_downloads,
            total_media_bytes,
            // The unified needs-review split: movies by item (movie-library
            // only — TV standalone files roll into their show), shows by whole
            // show (episodes roll up).
            needs_review_movies,
            needs_review_shows,
        })
    }

    /// One page of the unified needs-review list — the health page's Movies /
    /// TV Shows columns (Issue 6). Movies: movie-library items in any bucket
    /// (needs-review / fallback / missing-metadata), paginated with their
    /// bucket reason. TV: whole shows in the union of the three buckets,
    /// paginated, plus the extras roll-up — standalone TV-library files
    /// attributed to their parent show folder (path prefix) as per-show
    /// badges, with files whose folder matches no show aggregated into
    /// `orphan_extras` (info, not a count).
    pub async fn needs_review_page(
        &self,
        kind: NeedsReviewKind,
        page: u64,
        limit: u64,
    ) -> Result<NeedsReviewPage, ServiceError> {
        let limit_i = limit.clamp(1, 100) as i64;
        // Clamp the offset at i64::MAX so an absurd `page` cannot wrap the
        // u64 arithmetic negative (SQLite would treat a negative OFFSET as 0
        // and silently return page-1 content). An out-of-range page then
        // yields an empty page instead — correct for a sanity-checked query.
        let offset = page
            .saturating_sub(1)
            .saturating_mul(limit)
            .min(i64::MAX as u64) as i64;
        match kind {
            NeedsReviewKind::Movie => {
                let (total, items) = tokio::join!(
                    media_item::count_needs_review_movies(&self.pool),
                    media_item::find_needs_review_movies(&self.pool, limit_i, offset),
                );
                Ok(NeedsReviewPage {
                    total: total?,
                    items: items?,
                    shows: Vec::new(),
                    orphan_extras: 0,
                })
            }
            NeedsReviewKind::Tv => {
                // Sequential: this page must not hold four read connections at
                // once (the pool is a shared, deliberately small budget).
                let total = tv_show::count_missing_metadata(&self.pool).await?;
                let mut shows =
                    tv_show::find_needs_review_shows_paginated(&self.pool, limit_i, offset).await?;
                let standalone = media_item::find_tv_library_standalone_issues(&self.pool).await?;
                let title_map = tv_show::find_title_map(&self.pool).await?;

                // Extras roll-up: map every show's normalized title to its id,
                // then attribute each standalone file to the show whose folder
                // (first path segment after the library root) matches. Files
                // whose folder matches no show are info-only orphans.
                let show_by_folder: std::collections::HashMap<String, crate::ShowId> = title_map
                    .into_iter()
                    .map(|(id, title)| (normalize_folder_name(&title), id))
                    .collect();
                let mut extras_by_show: std::collections::HashMap<crate::ShowId, i64> =
                    std::collections::HashMap::new();
                let mut orphan_extras: i64 = 0;
                let library_roots: Vec<String> = library::find_all(&self.pool)
                    .await?
                    .into_iter()
                    .filter(|l| l.r#type == mariner_db::models::LibraryType::Tv)
                    .map(|l| l.path)
                    .filter(|p| !p.is_empty())
                    .collect();
                for item in standalone {
                    let folder = parent_folder_name(&item.path, &library_roots);
                    match folder.and_then(|f| show_by_folder.get(&normalize_folder_name(&f))) {
                        Some(show_id) => {
                            *extras_by_show.entry(show_id.clone()).or_default() += 1;
                        }
                        None => orphan_extras += 1,
                    }
                }
                for show in &mut shows {
                    show.unassigned_extras = extras_by_show.get(&show.id).copied().unwrap_or(0);
                }

                Ok(NeedsReviewPage {
                    total,
                    items: Vec::new(),
                    shows,
                    orphan_extras,
                })
            }
        }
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
    /// totals plus the capped row lists the UI renders.
    ///
    /// Sequential by design: the former fifteen-way join checked out the entire
    /// read pool for one admin page. Each statement is indexed and small, so
    /// the serial cost is negligible next to keeping the pool available.
    pub async fn media_health(&self) -> Result<MediaHealth, ServiceError> {
        let missing_total = media_item::count_missing(&self.pool).await?;
        let needs_review_total = media_metadata::count_needs_review(&self.pool).await?;
        let needs_review_show_total = tv_show::count_needs_review_shows(&self.pool).await?;
        let missing_rows = media_item::find_missing(&self.pool, 50).await?;
        let needs_review_rows = media_item::find_needs_review(&self.pool, 50).await?;
        let needs_review_show_rows = tv_show::find_needs_review_shows(&self.pool, 50).await?;
        let item_meta_total = media_item::count_missing_metadata(&self.pool).await?;
        let show_meta_total = tv_show::count_missing_metadata(&self.pool).await?;
        let item_meta_rows = media_item::find_missing_metadata(&self.pool, 50).await?;
        let show_meta_rows = tv_show::find_missing_metadata(&self.pool, 50).await?;
        let fallback_total = media_metadata::count_fallback_metadata(&self.pool).await?;
        let fallback_show_total = tv_show::count_fallback_shows(&self.pool).await?;
        let fallback_rows = media_item::find_fallback_metadata(&self.pool, 50).await?;
        let fallback_show_rows = tv_show::find_fallback_shows(&self.pool, 50).await?;
        let libraries = library::find_all(&self.pool).await?;

        Ok(MediaHealth {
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
        })
    }
}

// ── Needs-review helpers ────────────────────────────────────────────────────

/// The first path segment of an item path below its library root — the parent
/// show folder (e.g. `/media/TV Shows/Example Title (1999)/DVD Extras/x.mkv` with
/// root `/media/TV Shows` → `Example Title (1999)`). Returns `None` when no root
/// prefix matches or the relative path has no segments.
fn parent_folder_name(path: &str, library_roots: &[String]) -> Option<String> {
    let path = Path::new(path);
    let mut best: Option<(usize, String)> = None;
    for root in library_roots {
        let root_path = Path::new(root);
        // Strip the root prefix, keeping the first segment after it. The
        // longest matching root wins (sibling roots sharing a prefix).
        if let Ok(rel) = path.strip_prefix(root_path) {
            if let Some(first) = rel.components().next() {
                if let Some(name) = first.as_os_str().to_str() {
                    if best.as_ref().is_none_or(|(len, _)| root.len() > *len) {
                        best = Some((root.len(), name.to_owned()));
                    }
                }
            }
        }
    }
    best.map(|(_, name)| name)
}

/// Normalize a folder or show title for matching: strip a trailing
/// ` (YYYY)` release-year parenthetical (folder convention), then apply the
/// shared title normalizer (lowercase, non-alphanumerics → space, collapse).
fn normalize_folder_name(name: &str) -> String {
    let trimmed = name.trim();
    // Strip a trailing " (YYYY)" parenthetical so "Example Title (1999)" matches
    // the show title "Example Title".
    let without_year = if trimmed.ends_with(')') {
        if let Some(start) = trimmed.rfind(" (") {
            let candidate = &trimmed[start + 2..trimmed.len() - 1];
            let is_year = candidate.len() == 4 && candidate.chars().all(|c| c.is_ascii_digit());
            if is_year {
                trimmed[..start].trim()
            } else {
                trimmed
            }
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    mariner_providers::gateway::normalize_title(without_year)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_folder_strips_year_parenthetical() {
        assert_eq!(normalize_folder_name("Example Title (1999)"), "example title");
        assert_eq!(normalize_folder_name("Example Title"), "example title");
        assert_eq!(normalize_folder_name("South.Park"), "south park");
        assert_eq!(normalize_folder_name("The 100"), "the 100");
        // A non-year parenthetical is preserved.
        assert_eq!(normalize_folder_name("Show (Special)"), "show special");
    }

    #[test]
    fn parent_folder_picks_first_segment_under_longest_root() {
        let roots = vec!["/media/TV Shows".to_owned()];
        assert_eq!(
            parent_folder_name(
                "/media/TV Shows/Example Title (1999)/DVD Extras/Vol 1/title36.mkv",
                &roots
            ),
            Some("Example Title (1999)".to_owned())
        );
        // No root prefix match.
        assert_eq!(parent_folder_name("/other/path/x.mkv", &roots), None);
        // Longest root wins when multiple roots share a prefix.
        let multi = vec!["/media/TV".to_owned(), "/media/TV Shows".to_owned()];
        assert_eq!(
            parent_folder_name("/media/TV Shows/Example Title (1999)/x.mkv", &multi),
            Some("Example Title (1999)".to_owned())
        );
    }

    /// Production pool config: four connections, five-second acquire timeout.
    /// Thirty-two simultaneous counter pages must queue and finish rather than
    /// time out (the API layer maps the surviving errors to 5xx).
    #[tokio::test]
    async fn counts_survive_pool_saturation_with_production_timeout() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("mariner.db");
        let pool = mariner_db::init_pool_with(
            &db_path,
            &mariner_db::PoolConfig {
                max_connections: 4,
                acquire_timeout: std::time::Duration::from_secs(5),
                ..mariner_db::PoolConfig::default()
            },
        )
        .await
        .expect("pool");

        let dirs = StorageDirs::new(
            dir.path().to_path_buf(),
            dir.path().join("downloads"),
            dir.path().join("subtitles"),
            dir.path().join("hls"),
            dir.path().join("trickplay"),
            dir.path().join("remux"),
        );
        let service = SystemService::new(
            pool,
            "Mariner".to_owned(),
            dirs,
            None,
            std::time::Instant::now(),
        );

        let started = std::time::Instant::now();
        let mut handles = Vec::new();
        for _ in 0..32 {
            let service = service.clone();
            handles.push(tokio::spawn(async move { service.counts().await }));
        }

        for handle in handles {
            let counts = handle.await.expect("join").expect("counts");
            assert_eq!(counts.libraries, 0);
        }

        // The batch must finish inside the production acquire timeout; this is
        // the first-order latency guard until a real p95 target exists.
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "32 concurrent counts exceeded the 5 s acquire timeout: {:?}",
            started.elapsed()
        );
    }
}
