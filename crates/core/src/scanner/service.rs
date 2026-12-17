//! Filesystem scanner engine — walks library root paths and populates `media_items`.
//!
//! First scan inserts new files; rescans add change detection, missing-file marking and
//! reappearance detection. All filesystem I/O is `tokio::fs`, so it is safe to call from
//! HTTP handlers and from `mariner-bench`'s `tokio::main`.

use crate::events::{EventBus, LibraryScanned, ScanWalkProgress};
use crate::scanner::walker;
use crate::{ItemId, LibraryId, SeasonId};
use mariner_db::models::{Library, LibraryType, NewMediaItem, ScanPreload};
use mariner_db::write_actor::WriteActorHandle;
use mariner_naming::parse_filename;
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use thiserror::Error;

#[cfg(test)]
use crate::events::{DomainEvent, EventSubscriber};
#[cfg(test)]
use async_trait::async_trait;
#[cfg(test)]
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Errors from the scanner engine.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScanError {
    #[error("invalid path for library '{library_name}': {path} is {reason}")]
    InvalidLibraryPath {
        library_name: String,
        path: String,
        reason: String,
    },
    #[error("database error: {0}")]
    DatabaseError(String),
    #[error("filesystem error: {0}")]
    FsError(String),
}

/// A single recoverable issue encountered during a scan.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanIssue {
    /// Filesystem path (or directory) that triggered the issue.
    pub path: String,
    /// Human-readable description of the failure.
    pub message: String,
}

/// Summary of a library scan operation.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanReport {
    /// Files on disk whose extension matches the library type.
    pub files_found: usize,
    /// New `media_items` rows inserted.
    pub files_inserted: usize,
    /// Known files whose size and mtime are unchanged.
    pub files_skipped: usize,
    /// Known files whose size or mtime changed (updated in place).
    pub files_updated: usize,
    /// Known files no longer on disk; `missing_since` is set, never deleted.
    pub files_marked_missing: usize,
    /// Previously missing files found again; `missing_since` is cleared.
    pub files_reappeared: usize,
    /// Per-file issues collected during the walk; one issue never aborts the scan.
    pub issues: Vec<ScanIssue>,
}

/// The current Unix time in seconds, or `ScanError::DatabaseError` if the clock is
/// before the epoch. Duplicates `crate::util::now_secs` to keep this module's own
/// `ScanError` domain instead of coupling the two for one helper.
fn now_secs() -> Result<i64, ScanError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .map_err(|e| ScanError::DatabaseError(format!("system clock error: {e}")))
}

/// Normalize a show title for case-insensitive dedup.
fn normalize_name(s: &str) -> String {
    mariner_types::normalize_name(s)
}

// ---------------------------------------------------------------------------
// Preload
// ---------------------------------------------------------------------------

/// Preload the library's existing rows into a `HashMap<String, ScanPreload>` keyed by
/// path, so the walk does not issue one `SELECT` per file.
async fn preload_scan_data(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<HashMap<String, ScanPreload>, ScanError> {
    let rows = mariner_db::models::media_item::find_scan_preload_by_library_id(pool, library_id)
        .await
        .map_err(|e| ScanError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().map(|r| (r.path.clone(), r)).collect())
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// The scanner engine — owns the database pool and drives the two-phase filesystem scan.
/// Successful scans publish [`LibraryScanned`] so unrelated concerns can react.
#[derive(Clone)]
pub struct ScannerService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    events: EventBus,
}

impl ScannerService {
    /// Create a scanner backed by the given pool and an **empty** event bus: published
    /// events are silently discarded. Call [`Self::with_write_actor`] before scanning.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            events: EventBus::new(),
        }
    }

    /// Create a scanner that publishes domain events to the given bus.
    pub fn with_event_bus(pool: SqlitePool, events: EventBus) -> Self {
        Self {
            pool,
            write_actor: None,
            events,
        }
    }

    /// Attach a WriteActor handle — all writes route through the actor.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Parse TV filenames and scaffold `tv_shows`/`tv_seasons` rows, returning
    /// (show title, season) → `SeasonId` so items can carry their `season_id` at insert.
    async fn scaffold_tv_hierarchy(
        &self,
        library_id: LibraryId,
        scanned_files: &[crate::scanner::walker::ScannedFile],
    ) -> Result<HashMap<(String, i64), SeasonId>, ScanError> {
        // Dedup on the normalized title; store the original case for provider search and UI.
        let mut seen: HashSet<(String, i64)> = HashSet::new();
        let mut entries: Vec<(String, i64, String)> = Vec::new();
        for sf in scanned_files {
            if let Some(parsed) = parse_filename(Path::new(&sf.db_path), &LibraryType::Tv)
                && let Some(season_num) = parsed.season
            {
                let key = (normalize_name(&parsed.title), season_num);
                if seen.insert(key.clone()) {
                    entries.push((key.0, season_num, parsed.title.clone()));
                }
            }
        }

        if entries.is_empty() {
            return Ok(HashMap::new());
        }

        // Find-or-insert of shows/seasons runs atomically inside the actor.
        let wa = self.write_actor.as_ref().ok_or_else(|| {
            ScanError::DatabaseError(
                "write_actor not set — call with_write_actor() before running a scan".into(),
            )
        })?;

        wa.scaffold_tv_hierarchy(library_id, entries)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))
    }

    /// Scan a library's root path, inserting new files and detecting changes.
    /// Convenience wrapper over [`Self::scan_library_with_progress`] with no progress reporting.
    pub async fn scan_library(
        &self,
        library: &Library,
        root_path: &Path,
    ) -> Result<ScanReport, ScanError> {
        self.scan_library_with_progress(library, root_path, |_| {})
            .await
    }

    /// Scan a library's root path, calling `on_progress` with the cumulative file count at
    /// most every 100 files (never for skipped files, so the cost is bounded).
    ///
    /// Two phases: walk the filesystem into an in-memory buffer, then apply that buffer to
    /// the preloaded DB state in batched write-actor commands inside one transaction. This
    /// decouples filesystem I/O from database I/O and avoids the per-row fsync that
    /// dominated first-scan time.
    ///
    /// Rescans skip files with unchanged size/mtime, update changed ones in place without
    /// touching `media_metadata`, set `missing_since` on vanished files instead of deleting
    /// them, and clear it when they reappear. One unreadable path never aborts the scan.
    pub async fn scan_library_with_progress<F>(
        &self,
        library: &Library,
        root_path: &Path,
        mut on_progress: F,
    ) -> Result<ScanReport, ScanError>
    where
        F: FnMut(ScanWalkProgress) + Send + 'static,
    {
        // Validate the root path — `is_dir` already implies existence.
        if !root_path.is_dir() {
            let reason = if root_path.exists() {
                "not a directory"
            } else {
                "does not exist"
            };
            return Err(ScanError::InvalidLibraryPath {
                // Clone is fine on this error path.
                library_name: library.name.clone(),
                path: root_path.to_string_lossy().to_string(),
                reason: reason.to_owned(),
            });
        }

        let extensions = walker::matching_extensions(library.r#type);
        let preloaded = preload_scan_data(&self.pool, library.id.clone()).await?;
        let estimated_capacity = preloaded.len().max(512);

        let mut report = ScanReport {
            files_found: 0,
            files_inserted: 0,
            files_skipped: 0,
            files_updated: 0,
            files_marked_missing: 0,
            files_reappeared: 0,
            issues: Vec::new(),
        };

        // ── Phase 1: walk the filesystem, collect file metadata ─────────────

        let mut scanned_files: Vec<walker::ScannedFile> = Vec::with_capacity(estimated_capacity);
        let mut seen: HashSet<String> = HashSet::with_capacity(estimated_capacity);

        let mut files_found = 0u64;
        let progress_library_id = library.id.clone();

        walker::walk_directory(&mut walker::WalkDirectoryParams {
            root: root_path,
            extensions,
            scanned_files: &mut scanned_files,
            seen: &mut seen,
            report: &mut report,
            // TV libraries keep the show/season shape: a non-season dir below a show
            // (Featurettes, Deleted Scenes, …) is not descended, so no fake show is scaffolded.
            tv_layout: library.r#type == LibraryType::Tv,
            on_file_found: Some(Box::new(move || {
                files_found += 1;
                if files_found.is_multiple_of(100) {
                    on_progress(ScanWalkProgress {
                        library_id: progress_library_id.clone(),
                        files_found,
                    });
                }
            })),
        })
        .await;

        // ── Phase 1.5: TV hierarchy — scaffold shows & seasons from filenames ──

        // (show title, season) → SeasonId, so new items can carry season_id.
        let tv_seasons: HashMap<(String, i64), SeasonId> = if library.r#type == LibraryType::Tv {
            self.scaffold_tv_hierarchy(library.id.clone(), &scanned_files)
                .await?
        } else {
            HashMap::new()
        };

        // ── Phase 2: batch-process collected files against DB state ──────────

        let now = now_secs()?;
        let mut to_insert: Vec<NewMediaItem> = Vec::with_capacity(scanned_files.len());
        let mut to_update: Vec<(ItemId, i64, i64)> = Vec::new(); // (id, size, mtime)
        let mut reappeared_ids: Vec<ItemId> = Vec::new();

        for sf in &scanned_files {
            if let Some(preload) = preloaded.get(&sf.db_path) {
                if preload.missing_since.is_some() {
                    reappeared_ids.push(preload.id.clone());
                }
                if preload.size != sf.size || preload.mtime != sf.mtime {
                    to_update.push((preload.id.clone(), sf.size, sf.mtime));
                } else {
                    report.files_skipped += 1;
                }
            } else {
                let (season_id, episode_number) = if library.r#type == LibraryType::Tv {
                    parse_filename(Path::new(&sf.db_path), &LibraryType::Tv)
                        .and_then(|parsed| {
                            let key = (normalize_name(&parsed.title), parsed.season?);
                            tv_seasons
                                .get(&key)
                                .map(|sid| (Some(sid.clone()), parsed.episodes.first().copied()))
                        })
                        .unwrap_or((None, None))
                } else {
                    (None, None)
                };
                to_insert.push(
                    NewMediaItem::builder()
                        .library_id(library.id.clone())
                        .path(sf.db_path.clone())
                        .size(sf.size)
                        .mtime(sf.mtime)
                        .season_id(season_id)
                        .episode_number(episode_number)
                        .album_id(None)
                        .track_number(None)
                        .created_at(now)
                        .updated_at(now)
                        .build()
                        .map_err(|e| ScanError::DatabaseError(e.to_string()))?,
                );
            }
        }

        // Each batch is one WriteCommand — never a direct pool write.
        let wa = self.write_actor.as_ref().ok_or_else(|| {
            ScanError::DatabaseError(
                "write_actor not set — call with_write_actor() before running a scan".into(),
            )
        })?;

        let inserted = mariner_db::models::media_item::insert_batch(wa, &to_insert)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        report.files_inserted = inserted as usize;

        // Anything not inserted is a duplicate already in the DB (INSERT OR IGNORE races).
        report.files_skipped += to_insert.len() - (inserted as usize);

        mariner_db::models::media_item::update_size_mtime_batch(wa, &to_update)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        report.files_updated = to_update.len();

        mariner_db::models::media_item::clear_missing_batch(wa, &reappeared_ids)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        report.files_reappeared = reappeared_ids.len();

        // Mark files that were in the DB but NOT seen on disk.
        let mut missing_ids: Vec<ItemId> = Vec::new();
        for (path, preload) in &preloaded {
            if !seen.contains(path) && preload.missing_since.is_none() {
                missing_ids.push(preload.id.clone());
            }
        }

        mariner_db::models::media_item::mark_missing_batch(wa, &missing_ids, now)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        report.files_marked_missing = missing_ids.len();

        // Publish after the fact; subscribers react to the finished scan without
        // the scanner knowing them.
        self.events
            .publish(&LibraryScanned {
                library_id: library.id.clone(),
                report: report.clone(),
            })
            .await;

        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use mariner_db::models::{NewMediaMetadata, media_metadata};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    #[test]
    fn scan_error_display_is_stable() {
        assert_eq!(
            ScanError::InvalidLibraryPath {
                library_name: "Movies".into(),
                path: "/nope".into(),
                reason: "does not exist".into(),
            }
            .to_string(),
            "invalid path for library 'Movies': /nope is does not exist"
        );
        assert_eq!(
            ScanError::DatabaseError("disk full".into()).to_string(),
            "database error: disk full"
        );
        assert_eq!(
            ScanError::FsError("permission denied".into()).to_string(),
            "filesystem error: permission denied"
        );
    }

    async fn create_library(
        handle: &mariner_db::write_actor::WriteActorHandle,
        name: &str,
        r#type: LibraryType,
    ) -> Library {
        test_support::seed_library(handle, name, r#type, "").await
    }

    fn touch(path: &Path) {
        fs::write(path, b"content").expect("write test file");
    }

    /// Write content that produces a specific file size.
    fn touch_with_size(path: &Path, size: usize) {
        let content = vec![b'x'; size];
        fs::write(path, content).expect("write test file of size");
    }

    fn assert_no_issues(report: &ScanReport) {
        assert!(
            report.issues.is_empty(),
            "expected no issues, got: {:?}",
            report.issues
        );
    }

    /// Captures every `LibraryScanned` event it receives.
    #[derive(Clone)]
    struct CapturingSubscriber {
        scanned: Arc<Mutex<Vec<LibraryScanned>>>,
    }

    #[async_trait]
    impl EventSubscriber for CapturingSubscriber {
        fn interested_in(&self, event: &dyn DomainEvent) -> bool {
            event.event_name() == LibraryScanned::EVENT_NAME
        }

        async fn handle(&self, event: &dyn DomainEvent) {
            if let Some(ev) = event.as_any().downcast_ref::<LibraryScanned>() {
                self.scanned.lock().unwrap().push(ev.clone());
            }
        }
    }

    #[tokio::test]
    async fn scan_publishes_library_scanned_event() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("temp dir");
        touch(&dir.path().join("movie.mkv"));

        let scanned: Arc<Mutex<Vec<LibraryScanned>>> = Arc::new(Mutex::new(Vec::new()));
        let mut bus = EventBus::new();
        bus.subscribe(CapturingSubscriber {
            scanned: scanned.clone(),
        });

        let report = ScannerService::with_event_bus(pool.clone(), bus)
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan");

        assert_eq!(report.files_inserted, 1, "one file inserted");

        let scanned = scanned.lock().unwrap();
        assert_eq!(scanned.len(), 1, "exactly one LibraryScanned published");
        assert_eq!(scanned[0].library_id, lib.id);
        assert_eq!(scanned[0].report.files_inserted, 1);
        assert_eq!(scanned[0].report.files_found, 1);
    }

    #[tokio::test]
    async fn only_matching_extensions_are_inserted() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("video.mp4"));
        touch(&dir.path().join("video.mkv"));
        touch(&dir.path().join("song.mp3"));
        touch(&dir.path().join("image.jpg"));
        touch(&dir.path().join("README"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 2, "only .mp4 and .mkv match");
        assert_eq!(report.files_inserted, 2);
        assert_eq!(report.files_skipped, 0);
        assert_eq!(report.files_updated, 0);
        assert_eq!(report.files_marked_missing, 0);
        assert_eq!(report.files_reappeared, 0);
        assert_no_issues(&report);
    }

    #[tokio::test]
    async fn music_library_only_inserts_audio_extensions() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Music", LibraryType::Music).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("track.mp3"));
        touch(&dir.path().join("track.flac"));
        touch(&dir.path().join("video.mp4")); // Should be ignored.
        touch(&dir.path().join("doc.pdf")); // Should be ignored.

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 2);
        assert_eq!(report.files_inserted, 2);
        assert_no_issues(&report);
    }

    #[tokio::test]
    async fn other_library_inserts_nothing() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Other", LibraryType::Other).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("anything.mp4"));
        touch(&dir.path().join("data.bin"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 0);
        assert_eq!(report.files_inserted, 0);
        assert_no_issues(&report);
    }

    #[tokio::test]
    async fn hidden_files_and_directories_are_skipped() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("visible.mkv"));
        touch(&dir.path().join(".hidden.mkv"));
        let hidden_dir = dir.path().join(".subdir");
        fs::create_dir(&hidden_dir).expect("create hidden dir");
        touch(&hidden_dir.join("inside.mkv"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 1, "only the visible file");
        assert_eq!(report.files_inserted, 1);
        assert_no_issues(&report);
    }

    #[tokio::test]
    async fn second_scan_does_not_insert_duplicates() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("movie.mp4"));
        touch(&dir.path().join("movie.mkv"));

        // First scan inserts both.
        let report1 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 2);
        assert_eq!(report1.files_skipped, 0);

        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_found, 2, "both still found on disk");
        assert_eq!(report2.files_inserted, 0, "no new inserts");
        assert_eq!(report2.files_skipped, 2, "both unchanged");
        assert_eq!(report2.files_updated, 0, "no updates");
        assert_eq!(report2.files_marked_missing, 0, "no missing files");
        assert_eq!(report2.files_reappeared, 0, "no reappeared files");
        assert_no_issues(&report2);
    }

    #[tokio::test]
    async fn unchanged_file_produces_no_update() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        let report1 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 1);

        let item = mariner_db::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id.clone(),
        )
        .await
        .expect("find item");
        let orig_updated_at = item.updated_at;

        // Sleep so any write would land in a later second.
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;

        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_skipped, 1);
        assert_eq!(report2.files_updated, 0);

        let item_after = mariner_db::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id,
        )
        .await
        .expect("find item after");
        assert_eq!(
            item_after.updated_at, orig_updated_at,
            "unchanged file should not have updated_at changed"
        );
        assert_eq!(item_after.size, item.size);
        assert_eq!(item_after.mtime, item.mtime);
    }

    #[tokio::test]
    async fn changed_file_updates_size_mtime_without_touching_metadata() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        let report1 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 1);

        let item = mariner_db::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id.clone(),
        )
        .await
        .expect("find item");

        // A metadata row, as a real provider match would leave.
        let t = test_support::now_secs();
        let meta = test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Example Title".to_owned())
                .year(Some(1999))
                .runtime(Some(136))
                .overview(Some(
                    "A computer hacker learns about the true nature of reality.".to_owned(),
                ))
                .poster_url(Some("http://example.com/example_title.jpg".to_owned()))
                .provider(Some("tmdb".to_owned()))
                .provider_id(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("insert metadata");

        // Simulate a re-encode: different size and mtime.
        touch_with_size(&movie_path, 2048);

        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(
            report2.files_updated, 1,
            "file should be flagged as updated"
        );
        assert_eq!(report2.files_skipped, 0, "no skips");
        assert_eq!(report2.files_inserted, 0, "no inserts");

        // A size/mtime update must not delete or alter the metadata row.
        let meta_after = media_metadata::find_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("find metadata after update");
        assert_eq!(meta_after.id, meta.id, "metadata id unchanged");
        assert_eq!(meta_after.title, "Example Title", "title unchanged");
        assert_eq!(meta_after.year, Some(1999), "year unchanged");
        assert_eq!(
            meta_after.provider.as_deref(),
            Some("tmdb"),
            "provider unchanged"
        );

        let item_after = mariner_db::models::media_item::find_by_id(&pool, item.id)
            .await
            .expect("find item after");
        let new_meta = std::fs::metadata(&movie_path).expect("fs metadata");
        assert_eq!(
            item_after.size,
            new_meta.len() as i64,
            "size should match disk"
        );
        assert!(
            item_after.updated_at >= item.updated_at,
            "updated_at should advance"
        );
    }

    #[tokio::test]
    async fn unreadable_directory_does_not_abort_scan() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let good_dir = dir.path().join("good");
        fs::create_dir(&good_dir).expect("create good dir");
        touch(&good_dir.join("movie.mkv"));

        let bad_dir = dir.path().join("bad");
        fs::create_dir(&bad_dir).expect("create bad dir");
        touch(&bad_dir.join("lost.mkv"));
        // Unix-only: clear read permission on the directory.
        let mut perms = fs::metadata(&bad_dir).expect("metadata").permissions();
        perms.set_mode(0o000);
        fs::set_permissions(&bad_dir, perms).expect("set permissions");

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should complete despite unreadable dir");

        assert_eq!(report.files_found, 1, "only found the good file");
        assert_eq!(report.files_inserted, 1);
        assert!(
            !report.issues.is_empty(),
            "expected at least one issue for the unreadable directory"
        );

        // Restore permissions so TempDir can clean up.
        let mut writable = fs::metadata(&bad_dir)
            .expect("metadata for restore")
            .permissions();
        writable.set_mode(0o755);
        fs::set_permissions(&bad_dir, writable).expect("restore permissions");
    }

    #[tokio::test]
    async fn two_libraries_do_not_cross_contaminate() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib_a = create_library(&db.handle, "Movies A", LibraryType::Movie).await;
        let lib_b = create_library(&db.handle, "Movies B", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("shared.mkv"));

        let report_a = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib_a, dir.path())
            .await
            .expect("scan A");
        let report_b = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib_b, dir.path())
            .await
            .expect("scan B");

        assert_eq!(report_a.files_inserted, 1);
        assert_eq!(report_b.files_inserted, 1);

        let items_a = mariner_db::models::media_item::find_by_library_id(&pool, lib_a.id)
            .await
            .expect("items A");
        let items_b = mariner_db::models::media_item::find_by_library_id(&pool, lib_b.id)
            .await
            .expect("items B");

        assert_eq!(items_a.len(), 1);
        assert_eq!(items_b.len(), 1);
        assert_ne!(
            items_a[0].id, items_b[0].id,
            "each library has its own media_item row"
        );
    }

    #[tokio::test]
    async fn removed_file_gets_missing_since_without_deleting_or_touching_metadata() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");

        let item = mariner_db::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id.clone(),
        )
        .await
        .expect("find item");

        // A metadata row to prove a missing file never loses its match.
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Deleted Movie".to_owned())
                .year(Some(2000))
                .runtime(None)
                .overview(None)
                .poster_url(None)
                .provider(Some("tmdb".to_owned()))
                .provider_id(None)
                .release_date(None)
                .vote_average(None)
                .vote_count(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("insert metadata");

        fs::remove_file(&movie_path).expect("remove file");

        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_marked_missing, 1, "one file marked missing");
        assert_eq!(report2.files_inserted, 0, "no inserts");
        assert_eq!(report2.files_skipped, 0, "no skips");

        // The row is only flagged, never deleted.
        let item_after = mariner_db::models::media_item::find_by_id(&pool, item.id.clone())
            .await
            .expect("item should still exist (not deleted)");
        assert!(
            item_after.missing_since.is_some(),
            "missing_since should be set"
        );
        assert_eq!(item_after.path, item.path, "path should be preserved");

        // Verify the metadata row also survived.
        let meta_after = media_metadata::find_by_media_item_id(&pool, item.id)
            .await
            .expect("metadata should still exist");
        assert_eq!(
            meta_after.title, "Deleted Movie",
            "metadata title preserved"
        );
    }

    #[tokio::test]
    async fn reappeared_file_clears_missing_since() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");

        fs::remove_file(&movie_path).expect("remove file");

        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_marked_missing, 1);

        // Different content guarantees a changed size and mtime versus the preload.
        fs::write(&movie_path, b"new content, definitely different size")
            .expect("write reappeared file");

        let report3 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("third scan");
        assert_eq!(report3.files_reappeared, 1, "file reappeared");
        assert_eq!(report3.files_updated, 1, "size/mtime changed so updated");

        let item = mariner_db::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id,
        )
        .await
        .expect("find item");
        assert!(
            item.missing_since.is_none(),
            "missing_since should be NULL after reappearance"
        );
    }

    #[tokio::test]
    async fn nonexistent_root_path_returns_error() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;

        let err = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, Path::new("/this/path/does/not/exist"))
            .await
            .expect_err("should fail");

        assert!(
            matches!(&err, ScanError::InvalidLibraryPath { .. }),
            "expected InvalidLibraryPath, got: {err}"
        );
    }

    #[tokio::test]
    async fn root_path_is_file_returns_error() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");
        let file_path = dir.path().join("not_a_dir.mkv");
        touch(&file_path);

        let err = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, &file_path)
            .await
            .expect_err("should fail");

        assert!(
            matches!(&err, ScanError::InvalidLibraryPath { .. }),
            "expected InvalidLibraryPath, got: {err}"
        );
    }

    #[tokio::test]
    async fn symlink_loop_does_not_infinite_loop() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::create_dir(&a).expect("create dir a");
        fs::create_dir(&b).expect("create dir b");

        touch(&a.join("movie.mkv"));

        // a -> b -> a creates a loop.
        symlink(&b, a.join("link_to_b")).expect("symlink a -> b");
        symlink(&a, b.join("link_to_a")).expect("symlink b -> a");

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should not loop");

        assert_eq!(report.files_found, 1, "only the real file");
        assert_eq!(report.files_inserted, 1);
    }

    /// A symlinked directory must be traversed — the common pattern of symlinking a NAS
    /// mount or secondary drive into a library folder.
    #[tokio::test]
    async fn symlink_to_directory_is_traversed() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let real_dir = TempDir::new().expect("create real dir");
        touch(&real_dir.path().join("movie.mkv"));

        let link_name = dir.path().join("nas_mount");
        symlink(real_dir.path(), &link_name).expect("symlink to real dir");

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(
            report.files_found, 1,
            "file inside symlinked directory should be found"
        );
        assert_eq!(report.files_inserted, 1);
        assert_no_issues(&report);
    }

    #[tokio::test]
    async fn tv_scan_scaffolds_show_and_season() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        let show_dir = dir.path().join("Example Title");
        let season_dir = show_dir.join("s01");
        fs::create_dir_all(&season_dir).expect("create dirs");
        touch(&season_dir.join("E01.mkv"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_inserted, 1);

        let shows = mariner_db::models::tv_show::find_by_library_id(&pool, lib.id.clone())
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 1, "one show created");
        assert_eq!(
            shows[0].title, "Example Title",
            "title stored original-case"
        );

        let seasons = mariner_db::models::tv_season::find_by_show_id(&pool, shows[0].id.clone())
            .await
            .expect("find seasons");
        assert_eq!(seasons.len(), 1, "one season created");
        assert_eq!(seasons[0].season_number, 1);

        let items = mariner_db::models::media_item::find_by_library_id(&pool, lib.id)
            .await
            .expect("find items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].season_id, Some(seasons[0].id.clone()));
    }

    #[tokio::test]
    async fn tv_rescan_with_non_ascii_title_keeps_one_show() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        let show_dir = dir.path().join("Élite");
        fs::create_dir_all(show_dir.join("s01")).expect("create dirs");
        touch(&show_dir.join("s01").join("E01.mkv"));
        touch(&show_dir.join("s01").join("E02.mkv"));

        for _ in 0..2 {
            ScannerService::new(pool.clone())
                .with_write_actor(db.handle.clone())
                .scan_library(&lib, dir.path())
                .await
                .expect("scan should succeed");
        }

        let shows = mariner_db::models::tv_show::find_by_library_id(&pool, lib.id)
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 1, "repeated scan must not duplicate Élite");
        assert_eq!(shows[0].title, "Élite");
    }

    #[tokio::test]
    async fn tv_scan_deduplicates_show_across_seasons() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        let show_dir = dir.path().join("Example Title");
        fs::create_dir_all(show_dir.join("s01")).expect("create s01");
        fs::create_dir_all(show_dir.join("s02")).expect("create s02");
        touch(&show_dir.join("s01").join("E01.mkv"));
        touch(&show_dir.join("s02").join("E01.mkv"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_inserted, 2);

        let shows = mariner_db::models::tv_show::find_by_library_id(&pool, lib.id)
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 1, "only one show row");

        let seasons = mariner_db::models::tv_season::find_by_show_id(&pool, shows[0].id.clone())
            .await
            .expect("find seasons");
        assert_eq!(seasons.len(), 2, "two seasons");
        let nums: Vec<i64> = seasons.iter().map(|s| s.season_number).collect();
        assert!(nums.contains(&1));
        assert!(nums.contains(&2));
    }

    #[tokio::test]
    async fn tv_scan_ignores_extras_subtrees_under_a_show() {
        // Extras subtrees under a show are never descended, so a folder name like
        // "Deleted Scenes" cannot scaffold a fake 39-episode show.
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        let show = dir.path().join("Example Title (2013)");
        fs::create_dir_all(show.join("Season 01")).expect("create season");
        touch(&show.join("Season 01").join("Example Title S01E01.mkv"));
        touch(&show.join("Season 01").join("Example Title S01E02.mkv"));

        // Extras by name and by content, season-named folders inside an extras
        // container included.
        let featurettes = show.join("Featurettes");
        fs::create_dir_all(featurettes.join("Season 1").join("Deleted Scenes"))
            .expect("create deleted scenes");
        touch(
            &featurettes
                .join("Season 1")
                .join("Deleted Scenes")
                .join("S01E02 The Tagger.mkv"),
        );
        fs::create_dir_all(featurettes.join("Season 3")).expect("create season 3 extras");
        touch(&featurettes.join("Season 3").join("Get Your Cop On.mkv"));
        fs::create_dir_all(featurettes.join("Specials")).expect("create specials");
        touch(
            &featurettes
                .join("Specials")
                .join("S00E01 Six Minute Preview.mkv"),
        );
        fs::create_dir_all(show.join("Alternate Cuts")).expect("create alternate cuts");
        touch(&show.join("Alternate Cuts").join("S01E03 Alternate.mkv"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 2, "extras files are not walked");
        assert_eq!(report.files_inserted, 2);
        assert_no_issues(&report);

        let shows = mariner_db::models::tv_show::find_by_library_id(&pool, lib.id.clone())
            .await
            .expect("find shows");
        assert_eq!(
            shows.len(),
            1,
            "no fake 'Deleted Scenes' / 'Featurettes' / 'Specials' shows"
        );
        assert_eq!(shows[0].title, "Example Title");

        let items = mariner_db::models::media_item::find_by_library_id(&pool, lib.id)
            .await
            .expect("find items");
        assert_eq!(items.len(), 2, "only the real episodes are inserted");
    }

    #[tokio::test]
    async fn tv_rescan_marks_previously_scaffolded_extras_items_missing() {
        // Extras items from an older scan are no longer walked, so the rescan's "not seen
        // → missing" pass retires them.
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        let show = dir.path().join("Example Title (2013)");
        fs::create_dir_all(show.join("Season 01")).expect("create season");
        touch(&show.join("Season 01").join("Example Title S01E01.mkv"));

        let extras = [
            show.join("Featurettes/Season 1/Deleted Scenes/S01E02 The Tagger.mkv"),
            show.join("Featurettes/Season 3/Get Your Cop On.mkv"),
            show.join("Featurettes/Specials/S00E01 Six Minute Preview.mkv"),
        ];
        for path in &extras {
            fs::create_dir_all(path.parent().expect("extras dir")).expect("create extras dir");
            touch(path);
        }

        // Season-less rows are enough: the "not seen" pass keys on path.
        let now = crate::util::now_secs().expect("now");
        let legacy: Vec<NewMediaItem> = extras
            .iter()
            .map(|path| {
                NewMediaItem::builder()
                    .library_id(lib.id.clone())
                    .path(path.to_string_lossy().to_string())
                    .size(7)
                    .mtime(now)
                    .season_id(None)
                    .episode_number(None)
                    .album_id(None)
                    .track_number(None)
                    .created_at(now)
                    .updated_at(now)
                    .build()
                    .expect("valid item")
            })
            .collect();
        mariner_db::models::media_item::insert_batch(&db.handle, &legacy)
            .await
            .expect("seed legacy extras rows");

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 1);
        assert_eq!(report.files_marked_missing, 3, "legacy extras rows retire");
        assert_no_issues(&report);

        let items = mariner_db::models::media_item::find_by_library_id(&pool, lib.id)
            .await
            .expect("find items");
        let visible: Vec<_> = items.iter().filter(|i| i.missing_since.is_none()).collect();
        assert_eq!(visible.len(), 1, "only the real episode stays visible");
    }
}
