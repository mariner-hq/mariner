//! Maintenance-task seam: `MaintenanceTask` implementations run on a schedule
//! and are also driven from startup by the binary. `ImageMaintenance` keeps the
//! local artwork cache honest (LRU size cap, orphan sweep, self-healing rows).

use mariner_db::models::media_image::{self, CachedImageRow};
use mariner_db::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What one maintenance pass did — logged by the driver, asserted by tests.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MaintenanceReport {
    pub files_deleted: u64,
    pub rows_cleared: u64,
    /// Bytes freed by this pass.
    pub bytes_freed: u64,
    /// Total cached bytes remaining after the pass.
    pub cache_bytes: u64,
}

/// A periodic maintenance operation; must be deterministic in `now` (tests call
/// `run` directly) and must not block on user requests.
#[async_trait::async_trait]
pub trait MaintenanceTask: Send + Sync {
    /// Stable task name (logging + the future scheduler's registry).
    fn name(&self) -> &'static str;
    /// Run one pass at `now` (unix seconds).
    async fn run(&self, now: i64) -> MaintenanceReport;
}

/// The local artwork cache pass: LRU-evicts past `max_cache_mb` (deleting files and
/// clearing `cached_*` but never the row, so overrides survive), sweeps files with
/// no backing row plus empty dirs, and clears cache state on vanished files.
#[derive(Clone)]
pub struct ImageMaintenance {
    pool: SqlitePool,
    cache_dir: PathBuf,
    /// Eviction budget in MB; `0` disables size-based eviction.
    max_cache_mb: u64,
    /// Provider-specific maximum cache age in days (0 = no age eviction).
    provider_max_age_days: Vec<(&'static str, u32)>,
    write_actor: Option<WriteActorHandle>,
}

impl ImageMaintenance {
    pub fn new(pool: SqlitePool, cache_dir: PathBuf, max_cache_mb: u64) -> Self {
        Self {
            pool,
            cache_dir,
            max_cache_mb,
            provider_max_age_days: Vec::new(),
            write_actor: None,
        }
    }

    /// Evict cached artwork for providers with a configured maximum age
    /// (TMDb's cache limit). `0` leaves a provider's cache age-unbounded.
    pub fn with_provider_max_age_days(mut self, ages: Vec<(&'static str, u32)>) -> Self {
        self.provider_max_age_days = ages;
        self
    }

    fn provider_expired_cutoff(&self, provider: &str, now: i64) -> Option<i64> {
        self.provider_max_age_days.iter().find_map(|(name, days)| {
            (*days > 0 && provider.eq_ignore_ascii_case(name))
                .then(|| now.saturating_sub(i64::from(*days) * 86_400))
        })
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Clear a row's cache state; `cached_at IS NULL` makes the proxy refetch.
    async fn clear_row(&self, table: TableName, row: &CachedImageRow, now: i64) {
        let Some(wa) = &self.write_actor else {
            return;
        };
        if let Err(e) = wa
            .update(
                WritePriority::Low,
                table,
                vec!["cached_at", "cached_size", "updated_at"],
                vec![SqlValue::null(), SqlValue::null(), SqlValue::integer(now)],
                vec!["id"],
                vec![SqlValue::text(row.id.to_string())],
            )
            .await
        {
            tracing::warn!(image_id = %row.id, error = %e, "image cache-state clear failed (file already gone)");
        }
    }

    /// Remove cache files with no backing row plus now-empty per-subject dirs.
    async fn remove_orphans(&self, expected: &HashSet<PathBuf>, report: &mut MaintenanceReport) {
        let Ok(mut entries) = tokio::fs::read_dir(&self.cache_dir).await else {
            return;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            if path.is_dir() {
                self.remove_orphan_dir(&path, expected, report).await;
            } else if !expected.contains(&path)
                && let Ok(meta) = tokio::fs::metadata(&path).await
                && tokio::fs::remove_file(&path).await.is_ok()
            {
                report.files_deleted += 1;
                report.bytes_freed += meta.len();
            }
        }
    }

    /// One per-subject dir: `{cache_dir}/{subject_id}/{kind}/{image_id}`. Emptied kind
    /// dirs are removed, then the subject dir if nothing survives inside it.
    async fn remove_orphan_dir(
        &self,
        dir: &Path,
        expected: &HashSet<PathBuf>,
        report: &mut MaintenanceReport,
    ) {
        let Ok(mut kinds) = tokio::fs::read_dir(dir).await else {
            return;
        };
        let mut any_kind_kept = false;
        while let Ok(Some(kind_entry)) = kinds.next_entry().await {
            let kind_path = kind_entry.path();
            if !kind_path.is_dir() {
                // A stray file directly in the subject dir — clean it anyway.
                if !expected.contains(&kind_path) {
                    if let Ok(meta) = tokio::fs::metadata(&kind_path).await
                        && tokio::fs::remove_file(&kind_path).await.is_ok()
                    {
                        report.files_deleted += 1;
                        report.bytes_freed += meta.len();
                    }
                } else {
                    any_kind_kept = true;
                }
                continue;
            }
            let Ok(mut files) = tokio::fs::read_dir(&kind_path).await else {
                continue;
            };
            let mut kept_any = false;
            while let Ok(Some(file)) = files.next_entry().await {
                let file_path = file.path();
                if file_path.is_dir() {
                    continue;
                }
                if expected.contains(&file_path) {
                    kept_any = true;
                    continue;
                }
                if let Ok(meta) = tokio::fs::metadata(&file_path).await
                    && tokio::fs::remove_file(&file_path).await.is_ok()
                {
                    report.files_deleted += 1;
                    report.bytes_freed += meta.len();
                }
            }
            if kept_any {
                any_kind_kept = true;
            } else {
                // Every file in this kind dir was an orphan — drop the dir.
                let _ = tokio::fs::remove_dir(&kind_path).await;
            }
        }
        if !any_kind_kept {
            let _ = tokio::fs::remove_dir(dir).await;
        }
    }
}

#[async_trait::async_trait]
impl MaintenanceTask for ImageMaintenance {
    fn name(&self) -> &'static str {
        "images"
    }

    async fn run(&self, now: i64) -> MaintenanceReport {
        self.run_pass(now).await
    }
}

impl ImageMaintenance {
    /// The pass, split out of the trait impl to avoid `async_trait` boxing in tests.
    async fn run_pass(&self, now: i64) -> MaintenanceReport {
        let mut report = MaintenanceReport::default();

        // 1. Every cached row across the image tables, tagged with its table.
        let mut cached: Vec<(TableName, CachedImageRow)> = Vec::new();
        match media_image::find_cached_items(&self.pool).await {
            Ok(rows) => cached.extend(rows.into_iter().map(|r| (TableName::MediaItemImages, r))),
            Err(e) => {
                tracing::warn!(error = %e, "image maintenance: item rows unreadable");
                return report;
            }
        }
        match media_image::find_cached_shows(&self.pool).await {
            Ok(rows) => cached.extend(rows.into_iter().map(|r| (TableName::TvShowImages, r))),
            Err(e) => tracing::warn!(error = %e, "image maintenance: show rows unreadable"),
        }
        match media_image::find_cached_seasons(&self.pool).await {
            Ok(rows) => cached.extend(rows.into_iter().map(|r| (TableName::TvSeasonImages, r))),
            Err(e) => tracing::warn!(error = %e, "image maintenance: season rows unreadable"),
        }
        match media_image::find_cached_people(&self.pool).await {
            Ok(rows) => cached.extend(rows.into_iter().map(|r| (TableName::PeopleImages, r))),
            Err(e) => tracing::warn!(error = %e, "image maintenance: person rows unreadable"),
        }

        // 2. Reconcile disk with rows: self-heal vanished files, collect live ones.
        let mut expected: HashSet<PathBuf> = HashSet::new();
        let mut live: Vec<(TableName, CachedImageRow, PathBuf, u64)> = Vec::new();
        let mut cache_bytes: u64 = 0;
        for (table, row) in cached {
            let path = self
                .cache_dir
                .join(&row.subject_id)
                .join(&row.kind)
                .join(row.id.to_string());
            let size = row.cached_size.unwrap_or(0).max(0) as u64;
            if let Some(cutoff) = self.provider_expired_cutoff(&row.provider, now)
                && row.cached_at.is_some_and(|cached_at| cached_at <= cutoff)
            {
                if tokio::fs::try_exists(&path).await.unwrap_or(false)
                    && tokio::fs::remove_file(&path).await.is_ok()
                {
                    report.files_deleted += 1;
                    report.bytes_freed += size;
                }
                self.clear_row(table, &row, now).await;
                report.rows_cleared += 1;
                continue;
            }
            expected.insert(path.clone());
            if tokio::fs::try_exists(&path).await.unwrap_or(false) {
                cache_bytes = cache_bytes.saturating_add(size);
                live.push((table, row, path, size));
            } else {
                self.clear_row(table, &row, now).await;
                report.rows_cleared += 1;
            }
        }
        report.cache_bytes = cache_bytes;

        // 3. Size-cap LRU eviction (oldest-cached first).
        if self.max_cache_mb > 0 {
            let budget = self.max_cache_mb.saturating_mul(1024 * 1024);
            if cache_bytes > budget {
                live.sort_by_key(|(_, row, _, _)| row.cached_at.unwrap_or(0));
                let mut bytes = cache_bytes;
                for (table, row, path, size) in live {
                    if bytes <= budget {
                        break;
                    }
                    if tokio::fs::remove_file(&path).await.is_ok() {
                        self.clear_row(table, &row, now).await;
                        bytes = bytes.saturating_sub(size);
                        report.files_deleted += 1;
                        report.bytes_freed += size;
                        report.rows_cleared += 1;
                    }
                }
                report.cache_bytes = bytes;
            }
        }

        // 4. Orphan files (no backing row) + empty dirs.
        self.remove_orphans(&expected, &mut report).await;

        report
    }
}

pub async fn run_all(
    tasks: &[Arc<dyn MaintenanceTask>],
    now: i64,
) -> Vec<(&'static str, MaintenanceReport)> {
    let mut reports = Vec::with_capacity(tasks.len());
    for task in tasks {
        reports.push((task.name(), task.run(now).await));
    }
    reports
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ImageId;
    use crate::ItemId;
    use crate::test_support::{TestDb, now_secs, seed_library, seed_media_item, test_db};
    use mariner_db::models::library::LibraryType;
    use mariner_db::write_actor::{SqlValue, TableName, WritePriority};

    /// A cached image row plus its file on disk, seeded with the proxy's state.
    struct Seeded {
        row_id: ImageId,
        path: std::path::PathBuf,
        size: u64,
    }

    async fn seed_cached(
        db: &TestDb,
        cache_dir: &std::path::Path,
        item_id: &ItemId,
        kind: &str,
        url: &str,
        cached_at: i64,
        bytes: &[u8],
    ) -> Seeded {
        let row_id = ImageId::new();
        let path = cache_dir
            .join(item_id.to_string())
            .join(kind)
            .join(row_id.to_string());
        std::fs::create_dir_all(path.parent().expect("kind dir")).expect("mkdir");
        std::fs::write(&path, bytes).expect("write cache file");
        db.handle
            .upsert(
                WritePriority::Low,
                TableName::MediaItemImages,
                vec![
                    "id",
                    "media_item_id",
                    "kind",
                    "provider",
                    "url",
                    "content_type",
                    "cached_at",
                    "cached_size",
                    "created_at",
                    "updated_at",
                ],
                vec![
                    SqlValue::text(row_id.to_string()),
                    SqlValue::text(item_id.to_string()),
                    SqlValue::text(kind),
                    SqlValue::text("tmdb"),
                    SqlValue::text(url),
                    SqlValue::text("image/jpeg"),
                    SqlValue::integer(cached_at),
                    SqlValue::integer(bytes.len() as i64),
                    SqlValue::integer(now_secs()),
                    SqlValue::integer(now_secs()),
                ],
                vec!["media_item_id", "kind", "url"],
                vec![
                    "provider",
                    "content_type",
                    "cached_at",
                    "cached_size",
                    "updated_at",
                ],
            )
            .await
            .expect("seed cached image row");
        Seeded {
            row_id,
            path,
            size: bytes.len() as u64,
        }
    }

    async fn seed_item(db: &TestDb) -> ItemId {
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv")
            .await
            .id
    }

    fn maintenance(
        pool: &sqlx::SqlitePool,
        cache_dir: &std::path::Path,
        mb: u64,
    ) -> ImageMaintenance {
        ImageMaintenance::new(pool.clone(), cache_dir.to_path_buf(), mb)
    }

    #[tokio::test]
    async fn evicts_oldest_files_past_the_budget_and_clears_their_rows() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let item = seed_item(&db).await;
        // Three 1 MB cached files; budget 2 MB → the oldest one goes.
        let bytes = vec![0u8; 1024 * 1024];
        let oldest = seed_cached(
            &db,
            cache_dir.path(),
            &item,
            "poster",
            "https://a/p1.jpg",
            100,
            &bytes,
        )
        .await;
        let mid = seed_cached(
            &db,
            cache_dir.path(),
            &item,
            "backdrop",
            "https://a/b1.jpg",
            200,
            &bytes,
        )
        .await;
        let newest = seed_cached(
            &db,
            cache_dir.path(),
            &item,
            "still",
            "https://a/s1.jpg",
            300,
            &bytes,
        )
        .await;

        let report = maintenance(&db.pool, cache_dir.path(), 2)
            .with_write_actor(db.handle.clone())
            .run_pass(1_000)
            .await;

        assert_eq!(
            report.files_deleted, 1,
            "exactly the oldest file is evicted"
        );
        assert_eq!(report.rows_cleared, 1, "its row cache state is cleared");
        assert_eq!(report.bytes_freed, oldest.size);
        assert_eq!(report.cache_bytes, mid.size + newest.size, "budget met");
        assert!(!oldest.path.exists(), "oldest file gone");
        assert!(mid.path.exists() && newest.path.exists());

        // The evicted row's cache state is cleared so a fresh resolve refetches;
        // rows survive eviction, only files and `cached_*` go.
        let rows = media_image::find_by_item_id(&db.pool, item.clone())
            .await
            .expect("rows");
        assert_eq!(rows.len(), 3, "rows survive eviction");
        let cleared = rows
            .iter()
            .find(|r| r.id == oldest.row_id)
            .expect("oldest row");
        assert!(
            cleared.cached_at.is_none(),
            "oldest row cache state cleared"
        );
        assert_eq!(rows.iter().filter(|r| r.cached_at.is_some()).count(), 2);
    }

    #[tokio::test]
    async fn zero_budget_disables_eviction() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let item = seed_item(&db).await;
        seed_cached(
            &db,
            cache_dir.path(),
            &item,
            "poster",
            "https://a/p1.jpg",
            100,
            &[0u8; 64],
        )
        .await;

        let report = maintenance(&db.pool, cache_dir.path(), 0)
            .run_pass(1_000)
            .await;

        assert_eq!(report.files_deleted, 0, "budget 0 = no size eviction");
        assert!(report.cache_bytes > 0);
    }

    #[tokio::test]
    async fn evicts_provider_cached_images_past_configured_age() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let item = seed_item(&db).await;
        let now = 1_000_000;
        let old = seed_cached(
            &db,
            cache_dir.path(),
            &item,
            "poster",
            "https://a/old.jpg",
            100,
            &[0u8; 64],
        )
        .await;
        let fresh = seed_cached(
            &db,
            cache_dir.path(),
            &item,
            "backdrop",
            "https://a/fresh.jpg",
            now - 3600,
            &[0u8; 64],
        )
        .await;

        let report = maintenance(&db.pool, cache_dir.path(), 0)
            .with_provider_max_age_days(vec![("tmdb", 1)])
            .with_write_actor(db.handle.clone())
            .run_pass(now)
            .await;

        assert_eq!(report.files_deleted, 1);
        assert_eq!(report.rows_cleared, 1);
        assert_eq!(report.bytes_freed, old.size);
        assert_eq!(report.cache_bytes, fresh.size);
        assert!(!old.path.exists(), "aged provider cache file removed");
        assert!(fresh.path.exists(), "fresh cache file survives");
        let rows = media_image::find_by_item_id(&db.pool, item.clone())
            .await
            .expect("rows");
        assert!(
            rows.iter()
                .find(|r| r.id == old.row_id)
                .expect("old row")
                .cached_at
                .is_none()
        );
        assert!(
            rows.iter()
                .find(|r| r.id == fresh.row_id)
                .expect("fresh row")
                .cached_at
                .is_some()
        );
    }

    #[tokio::test]
    async fn clears_rows_whose_file_vanished() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let item = seed_item(&db).await;
        let seeded = seed_cached(
            &db,
            cache_dir.path(),
            &item,
            "poster",
            "https://a/p1.jpg",
            100,
            &[0u8; 64],
        )
        .await;
        std::fs::remove_file(&seeded.path).expect("remove cache file");

        let report = maintenance(&db.pool, cache_dir.path(), 0)
            .with_write_actor(db.handle.clone())
            .run_pass(1_000)
            .await;

        assert_eq!(
            report.rows_cleared, 1,
            "self-heal clears the stale cache state"
        );
        let rows = media_image::find_by_item_id(&db.pool, item.clone())
            .await
            .expect("rows");
        assert!(rows[0].cached_at.is_none(), "row refetches on next request");
    }

    #[tokio::test]
    async fn removes_orphan_files_and_empty_dirs() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let item = seed_item(&db).await;
        let seeded = seed_cached(
            &db,
            cache_dir.path(),
            &item,
            "poster",
            "https://a/p1.jpg",
            100,
            &[0u8; 64],
        )
        .await;

        // An orphan: a file with no backing row (e.g. a re-enrichment changed the
        // URL), plus a tmp leftover.
        let orphan_dir = cache_dir.path().join("dead-subject").join("poster");
        std::fs::create_dir_all(&orphan_dir).expect("orphan dir");
        let orphan = orphan_dir.join("dead-image-id");
        std::fs::write(&orphan, b"orphan bytes").expect("orphan file");
        let tmp = seeded.path.with_extension("tmp12345");
        std::fs::write(&tmp, b"interrupted").expect("tmp file");

        let report = maintenance(&db.pool, cache_dir.path(), 0)
            .with_write_actor(db.handle.clone())
            .run_pass(1_000)
            .await;

        assert_eq!(report.files_deleted, 2, "orphan + tmp leftover removed");
        assert!(!orphan.exists() && !tmp.exists());
        assert!(seeded.path.exists(), "expected files survive");
        assert!(
            !cache_dir.path().join("dead-subject").exists(),
            "empty subject dir removed"
        );
    }

    #[tokio::test]
    async fn name_is_stable_and_report_is_deterministic() {
        let db = test_db().await;
        let cache_dir = tempfile::tempdir().expect("cache tempdir");
        let task = maintenance(&db.pool, cache_dir.path(), 0);
        assert_eq!(task.name(), "images");
        let a = task.run_pass(1_000).await;
        let b = task.run_pass(1_000).await;
        assert_eq!(a, b, "same input, same report");
    }
}
