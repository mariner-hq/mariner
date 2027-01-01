//! System service — admin-facing server introspection: identity, health
//! counters, and storage, all read from real state (never fabricated).

use crate::config::find_setting_def;
use crate::config_store::ConfigStore;
use crate::services::ServiceError;
use crate::{LibraryId, ShowId};
use mariner_db::models::{download, library, media_item, media_metadata, session, tv_show, user};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// OIDC status as exposed to admins — identity and provisioning only, never the secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OidcStatus {
    pub issuer_url: Option<String>,
    pub auto_provision: bool,
}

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
    /// Present MOVIE-library items needing a metadata match; TV standalone files roll up.
    pub needs_review_movies: i64,
    /// TV shows needing enrichment — no poster, or a present episode without metadata.
    pub needs_review_shows: i64,
}

/// Which needs-review column a page request targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeedsReviewKind {
    Movie,
    Tv,
}

/// One page of the unified needs-review list; exactly one of `items`/`shows` is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedsReviewPage {
    /// True bucket total across ALL pages.
    pub total: i64,
    /// Movie-kind rows (each carries its bucket `reason`).
    pub items: Vec<media_item::HealthItem>,
    /// TV-kind rows (reason folded; `unassigned_extras` per show).
    pub shows: Vec<tv_show::ShowHealthItem>,
    /// TV-kind: standalone files whose folder matched no show — info, not a count.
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
    /// The library's type (`movie`/`tv`/`music`/`other`) for grouping storage.
    pub library_type: String,
}

/// One matched show's episode-gap report row (local vs provider coverage).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowEpisodeGaps {
    pub id: ShowId,
    pub title: String,
    pub local_unmatched: i64,
    pub provider_only: i64,
    pub special_gaps: i64,
    pub local_paths: Vec<String>,
    pub provider_slots: Vec<String>,
    pub local_paths_truncated: bool,
    pub provider_slots_truncated: bool,
}

const HEALTH_COLLISION_LIMIT: i64 = 50;
const HEALTH_EPISODE_GAP_SHOW_LIMIT: i64 = 25;
const HEALTH_EPISODE_GAP_DETAIL_LIMIT: i64 = 20;

/// Media-library health snapshot: bucket totals plus the capped row lists the UI
/// renders. `*_total` counts are uncapped, `*_rows` are capped; episodes roll up.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaHealth {
    /// Present-file episode collisions and their total.
    pub collision_total: i64,
    pub collision_rows: Vec<media_item::ScanCollisionView>,
    /// Matched shows with remaining episode-level gaps.
    pub episode_gap_total: i64,
    pub episode_gap_rows: Vec<ShowEpisodeGaps>,
    pub missing_total: i64,
    pub needs_review_total: i64,
    pub missing_rows: Vec<media_item::HealthItem>,
    pub needs_review_rows: Vec<media_item::HealthItem>,
    /// TV shows with any episode flagged needs-review.
    pub needs_review_show_total: i64,
    pub needs_review_show_rows: Vec<tv_show::ShowHealthItem>,
    pub item_meta_total: i64,
    /// Items stuck with a filename-title fallback (`provider = 'fallback'`).
    pub fallback_total: i64,
    pub fallback_rows: Vec<media_item::HealthItem>,
    pub fallback_show_total: i64,
    pub fallback_show_rows: Vec<tv_show::ShowHealthItem>,
    pub unmatched_total: i64,
    pub unmatched_rows: Vec<media_item::HealthItem>,
    pub unmatched_show_total: i64,
    pub unmatched_show_rows: Vec<tv_show::ShowHealthItem>,
    /// TV shows missing enrichment; seasons and episodes roll up into the show.
    pub show_meta_total: i64,
    pub item_meta_rows: Vec<media_item::HealthItem>,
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

/// The server-owned directories the storage report measures.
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

/// Server introspection: version, uptime, counts, storage, OIDC. The filesystem
/// probes are blocking, so handlers run them in `spawn_blocking`; this service only
/// does the async DB halves.
#[derive(Debug, Clone)]
pub struct SystemService {
    pool: SqlitePool,
    server_name: String,
    dirs: StorageDirs,
    oidc: Option<OidcStatus>,
    started_at: Instant,
    /// Runtime config store; when present the hot `server.name` override applies.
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

    /// Attach the runtime config store, enabling the hot `server.name` override.
    pub fn with_config_store(mut self, store: Arc<ConfigStore>) -> Self {
        self.config_store = Some(store);
        self
    }

    pub fn version() -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    /// The configured server display name (hot: reads the runtime store).
    pub fn server_name(&self) -> String {
        if let Some(store) = &self.config_store
            && let Some(def) = find_setting_def("server.name")
            && let Some(name) = store.get(def).as_str()
        {
            return name.to_owned();
        }
        self.server_name.clone()
    }

    /// Seconds since the server process started.
    pub fn uptime_seconds(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    pub fn oidc_status(&self) -> Option<&OidcStatus> {
        self.oidc.as_ref()
    }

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

    /// The aggregate counters. Reads are sequential on purpose: eleven concurrent
    /// queries would take the whole read pool and starve other requests; each is an
    /// indexed count, so serial cost is small.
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
            needs_review_movies,
            needs_review_shows,
        })
    }

    /// One page of the unified needs-review list. Movies are movie-library items in
    /// any bucket with their reason; TV is whole shows in the union plus standalone
    /// files attributed to their show folder (unmatched become `orphan_extras`).
    pub async fn needs_review_page(
        &self,
        kind: NeedsReviewKind,
        page: u64,
        limit: u64,
    ) -> Result<NeedsReviewPage, ServiceError> {
        let limit_i = limit.clamp(1, 100) as i64;
        // Clamp the offset at i64::MAX so an absurd `page` cannot wrap negative
        // (SQLite treats a negative OFFSET as 0); an out-of-range page comes back empty.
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
                // Sequential so this page never holds four read connections at once.
                let total = tv_show::count_missing_metadata(&self.pool).await?;
                let mut shows =
                    tv_show::find_needs_review_shows_paginated(&self.pool, limit_i, offset).await?;
                let orphan_extras = attribute_extras(&self.pool, &mut shows).await?;

                Ok(NeedsReviewPage {
                    total,
                    items: Vec::new(),
                    shows,
                    orphan_extras,
                })
            }
        }
    }

    /// Per-library storage footprint (DB half; fs probes are the handler's job).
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

    /// Media-library health snapshot: bucket totals plus the capped row lists.
    /// Sequential by design — each statement is indexed and small, so keeping the
    /// read pool available beats concurrency.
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
        let (unmatched_total, unmatched_rows) = media_item::unmatched_items(&self.pool).await?;
        let (unmatched_show_total, unmatched_show_rows) =
            tv_show::unmatched_shows(&self.pool).await?;
        let (collision_total, collision_rows) =
            media_item::scan_collisions(&self.pool, HEALTH_COLLISION_LIMIT).await?;
        let (episode_gap_total, gap_rows) =
            tv_show::find_episode_gap_shows(&self.pool, HEALTH_EPISODE_GAP_SHOW_LIMIT).await?;
        let show_ids: Vec<ShowId> = gap_rows.iter().map(|g| g.id.clone()).collect();
        let mut details = tv_show::episode_gap_details_for_shows(
            &self.pool,
            &show_ids,
            HEALTH_EPISODE_GAP_DETAIL_LIMIT,
        )
        .await?;
        let mut episode_gap_rows = Vec::with_capacity(gap_rows.len());
        for gap in gap_rows {
            let (local_paths, provider_slots) = details.remove(&gap.id).unwrap_or_default();
            let local_paths_truncated = gap.unmatched_local > local_paths.len() as i64;
            let provider_slots_truncated = gap.provider_only > provider_slots.len() as i64;
            episode_gap_rows.push(ShowEpisodeGaps {
                id: gap.id,
                title: gap.title,
                local_unmatched: gap.unmatched_local,
                provider_only: gap.provider_only,
                special_gaps: gap.special_gaps,
                local_paths,
                provider_slots,
                local_paths_truncated,
                provider_slots_truncated,
            });
        }
        let libraries = library::find_all(&self.pool).await?;

        Ok(MediaHealth {
            collision_total,
            collision_rows,
            episode_gap_total,
            episode_gap_rows,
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
            unmatched_total,
            unmatched_rows,
            unmatched_show_total,
            unmatched_show_rows,
            libraries,
        })
    }
}

// ── Needs-review helpers ────────────────────────────────────────────────────

/// Count global orphans even when the matching show is on another page. Retain
/// one counter per affected folder, never every file and every show.
async fn attribute_extras(
    pool: &SqlitePool,
    shows: &mut [tv_show::ShowHealthItem],
) -> Result<i64, ServiceError> {
    use std::collections::HashMap;
    let mut folders: HashMap<(LibraryId, String), (i64, Option<ShowId>)> = HashMap::new();
    let mut orphans = 0;
    media_item::visit_tv_standalone_paths(pool, |library, root, path| {
        if let Some(name) = parent_folder_name(path, root) {
            folders
                .entry((library, normalize_folder_name(name)))
                .or_default()
                .0 += 1;
        } else {
            orphans += 1;
        }
    })
    .await?;
    if folders.is_empty() {
        return Ok(orphans);
    }
    tv_show::visit_titles(pool, |library, id, title| {
        if let Some((_, owner)) = folders.get_mut(&(library, normalize_folder_name(title))) {
            // Same normalized name in one library: make attribution independent of scan order.
            if owner.as_ref().is_none_or(|old| id.as_str() < old.as_str()) {
                *owner = Some(id);
            }
        }
    })
    .await?;
    let mut page: HashMap<_, _> = shows
        .iter_mut()
        .map(|show| (&show.id, &mut show.unassigned_extras))
        .collect();
    for (count, owner) in folders.into_values() {
        match owner {
            Some(id) => {
                if let Some(value) = page.get_mut(&id) {
                    **value += count;
                }
            }
            None => orphans += count,
        }
    }
    Ok(orphans)
}

/// The first path segment of an item path below its library root — the parent show
/// folder (e.g. `Example Title (1999)` under `/media/TV Shows`); `None` on no match.
fn parent_folder_name<'a>(path: &'a str, library_root: &str) -> Option<&'a str> {
    if library_root.is_empty() {
        return None;
    }
    Path::new(path)
        .strip_prefix(library_root)
        .ok()?
        .components()
        .next()?
        .as_os_str()
        .to_str()
}

/// Normalize a folder or show title for matching: strip a trailing ` (YYYY)`
/// release-year parenthetical, then apply the shared title normalizer.
fn normalize_folder_name(name: &str) -> String {
    let trimmed = name.trim();
    // Strip a trailing " (YYYY)" so "Example Title (1999)" matches "Example Title".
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
        assert_eq!(
            normalize_folder_name("Example Title (1999)"),
            "example title"
        );
        assert_eq!(normalize_folder_name("Example Title"), "example title");
        assert_eq!(normalize_folder_name("South.Park"), "south park");
        assert_eq!(normalize_folder_name("The 100"), "the 100");
        // A non-year parenthetical is preserved.
        assert_eq!(normalize_folder_name("Show (Special)"), "show special");
    }

    #[test]
    fn parent_folder_picks_first_segment_under_owning_library() {
        let root = "/media/TV Shows";
        assert_eq!(
            parent_folder_name(
                "/media/TV Shows/Example Title (1999)/DVD Extras/Vol 1/title36.mkv",
                root
            ),
            Some("Example Title (1999)")
        );
        assert_eq!(parent_folder_name("/other/path/x.mkv", root), None);
        assert_eq!(parent_folder_name("/other/path/x.mkv", ""), None);
        assert_eq!(
            parent_folder_name("/media/TV Shows/Example Title (1999)/x.mkv", "/media"),
            Some("TV Shows")
        );
    }

    #[tokio::test]
    async fn off_page_titles_resolve_extras_only_in_their_own_library() {
        use crate::test_support::{seed_library, seed_media_item, seed_tv_show, test_db};
        let db = test_db().await;
        let tv = seed_library(&db.handle, "First", crate::LibraryType::Tv, "/tv").await;
        let other = seed_library(&db.handle, "Second", crate::LibraryType::Tv, "/other").await;
        seed_tv_show(&db.handle, &tv.id, "Example", None).await;
        seed_media_item(&db.handle, &tv.id, "/tv/Example (1999)/extra.mkv").await;
        seed_media_item(&db.handle, &other.id, "/other/Example/extra.mkv").await;
        assert_eq!(attribute_extras(&db.pool, &mut []).await.unwrap(), 1);
    }

    /// Production pool config: four connections, five-second acquire timeout. Thirty-
    /// two simultaneous counter pages must queue and finish rather than time out.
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

        // The batch must finish inside the production acquire timeout until a real
        // p95 target exists.
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "32 concurrent counts exceeded the 5 s acquire timeout: {:?}",
            started.elapsed()
        );
    }
}
