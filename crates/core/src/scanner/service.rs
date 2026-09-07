//! Filesystem scanner engine — walks library root paths and populates `media_items`.
//!
//! First scan inserts new files; subsequent rescans add change detection,
//! missing-file marking, and reappearance detection on top of that.
//!
//! # Async safety
//!
//! All filesystem I/O in the scanner uses `tokio::fs` (async) throughout —
//! `tokio::fs::read_dir`, `tokio::fs::symlink_metadata`, `tokio::fs::canonicalize`.
//! The scanner is safe to call from HTTP request handlers (trigger-scan,
//! scheduled rescan).
//!
//! The `mariner-bench` binary also calls `scan_library` from a `tokio::main`
//! context; the async I/O there is purely sequential (single bench thread) and
//! does not contend with other tasks.

use crate::domain::{ItemId, LibraryId, SeasonId};
use crate::events::{EventBus, LibraryScanned, ScanWalkProgress};
use crate::filename_parser;
use crate::models::{Library, LibraryType, NewMediaItem, ScanPreload};
use crate::scanner::walker;
use crate::write_actor::WriteActorHandle;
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
pub enum ScanError {
    /// The library's root path does not exist or is not a directory.
    #[error("invalid path for library '{library_name}': {path} is {reason}")]
    InvalidLibraryPath {
        library_name: String,
        path: String,
        reason: String,
    },
    /// A database-level error.
    #[error("database error: {0}")]
    DatabaseError(String),
    /// A filesystem-level error that prevented the scan from starting.
    #[error("filesystem error: {0}")]
    FsError(String),
}

/// A single recoverable issue encountered during a scan.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanIssue {
    /// The filesystem path (or directory) that triggered the issue.
    pub path: String,
    /// Human-readable description of the failure.
    pub message: String,
}

/// Summary of a library scan operation.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanReport {
    /// Total files found on disk whose extension matches the library type.
    pub files_found: usize,
    /// Files that were not already in `media_items` and were inserted.
    pub files_inserted: usize,
    /// Files already present in `media_items` with unchanged size/mtime.
    pub files_skipped: usize,
    /// Files whose size or mtime changed (updated in place).
    pub files_updated: usize,
    /// Previously-known files no longer found on disk (marked `missing_since`).
    pub files_marked_missing: usize,
    /// Files previously marked missing that reappeared (`missing_since` cleared).
    pub files_reappeared: usize,
    /// Per-file/per-directory issues encountered during the walk.
    /// A single issue does not abort the whole scan.
    pub issues: Vec<ScanIssue>,
}

/// Produce the current Unix time in seconds, or a `ScanError::DatabaseError`
/// if the system clock is before the epoch (practically impossible).
///
/// This duplicates `crate::util::now_secs()` because the scanner maps to its
/// own `ScanError` domain type, not `ModelError`. Adding a `From<ModelError>`
/// impl for `ScanError` would couple these modules unnecessarily for a
/// one-line helper — the duplication is intentional and bounded.
fn now_secs() -> Result<i64, ScanError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .map_err(|e| ScanError::DatabaseError(format!("system clock error: {e}")))
}

/// Normalize a show title for case-insensitive dedup.
fn normalize_name(s: &str) -> String {
    s.trim().to_lowercase()
}

// ---------------------------------------------------------------------------
// Preload
// ---------------------------------------------------------------------------

/// Preload scan data for a library into a `HashMap<String, ScanPreload>` keyed
/// by path. This avoids doing one `SELECT` per file during the walk.
async fn preload_scan_data(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<HashMap<String, ScanPreload>, ScanError> {
    let rows = crate::models::media_item::find_scan_preload_by_library_id(pool, library_id)
        .await
        .map_err(|e| ScanError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().map(|r| (r.path.clone(), r)).collect())
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// The scanner engine — owns the database pool and drives the two-phase
/// filesystem scan. Represents exactly one business capability.
///
/// Also owns an [`EventBus`]: a successful scan publishes [`LibraryScanned`]
/// so unrelated concerns (search index, cache refresh, notifications) can
/// react without the scanner knowing about them.
#[derive(Clone)]
pub struct ScannerService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    events: EventBus,
}

impl ScannerService {
    /// Create a scanner backed by the given pool.
    ///
    /// The scanner starts with an **empty** event bus — any
    /// [`LibraryScanned`] events it publishes are silently discarded.
    /// This is the right constructor for benchmarks and one-shot CLI
    /// scans where no subscribers exist. For the HTTP server, use
    /// [`with_event_bus`](Self::with_event_bus) to share the bus
    /// registered in `AppState`.
    ///
    /// Call [`Self::with_write_actor`] before running a scan.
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

    /// Parse TV filenames from scanned files and scaffold `tv_shows` and
    /// `tv_seasons` rows. Returns a map of (show_title, season_number) →
    /// `SeasonId` so items can carry their `season_id` at insert time.
    async fn scaffold_tv_hierarchy(
        &self,
        library_id: LibraryId,
        scanned_files: &[crate::scanner::walker::ScannedFile],
    ) -> Result<HashMap<(String, i64), SeasonId>, ScanError> {
        // Collect unique (normalized_title, season_num, original_title) triples.
        // The normalized form is used for dedup; the original case is stored
        // so provider search and UI display use proper-cased names.
        let mut seen: HashSet<(String, i64)> = HashSet::new();
        let mut entries: Vec<(String, i64, String)> = Vec::new();
        for sf in scanned_files {
            if let Some(parsed) =
                filename_parser::parse_filename(Path::new(&sf.db_path), &LibraryType::Tv)
            {
                if let Some(season_num) = parsed.season {
                    let key = (normalize_name(&parsed.title), season_num);
                    if seen.insert(key.clone()) {
                        entries.push((key.0, season_num, parsed.title.clone()));
                    }
                }
            }
        }

        if entries.is_empty() {
            return Ok(HashMap::new());
        }

        // The find-or-insert of shows/seasons is atomic inside the actor (D3).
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
    ///
    /// Convenience wrapper around [`scan_library_with_progress`](Self::scan_library_with_progress)
    /// with no progress reporting — used by benchmarks and existing callers.
    pub async fn scan_library(
        &self,
        library: &Library,
        root_path: &Path,
    ) -> Result<ScanReport, ScanError> {
        self.scan_library_with_progress(library, root_path, |_| {})
            .await
    }

    /// Scan a library's root path, invoking `on_progress` periodically during
    /// the filesystem walk with the cumulative file count.
    ///
    /// The callback is invoked at most every 100 files and never for skipped
    /// files (non-matching extension, hidden, symlink loops), so the cost is
    /// bounded. Everything else behaves exactly like [`scan_library`](Self::scan_library).
    ///
    /// Uses a **two-phase** approach:
    /// 1. Walk the filesystem, collecting file metadata into an in-memory buffer.
    /// 2. Process the buffer against the preloaded DB state in batched operations.
    ///
    /// This decouples filesystem I/O from database I/O and allows bulk INSERT
    /// within a single transaction — eliminating the per-row fsync overhead
    /// that previously dominated first-scan time.
    ///
    /// Incremental-rescan behaviour:
    /// - Files already known with unchanged size/mtime are skipped (counted).
    /// - Files whose size or mtime changed are updated in place (`files_updated`).
    ///   Their `media_metadata` rows are **not** touched.
    /// - Previously-known files not found on disk get `missing_since` set
    ///   (`files_marked_missing`). They are **not** deleted.
    /// - Files previously marked missing that reappear have `missing_since`
    ///   cleared (`files_reappeared`).
    ///
    /// A single unreadable file or directory does not abort the whole scan —
    /// issues accumulate in the returned `ScanReport`.
    pub async fn scan_library_with_progress<F>(
        &self,
        library: &Library,
        root_path: &Path,
        mut on_progress: F,
    ) -> Result<ScanReport, ScanError>
    where
        F: FnMut(ScanWalkProgress) + Send + 'static,
    {
        // Validate the root path — `is_dir()` already implies existence.
        if !root_path.is_dir() {
            let reason = if root_path.exists() {
                "not a directory"
            } else {
                "does not exist"
            };
            return Err(ScanError::InvalidLibraryPath {
                // Clone: moving library name into the error variant by value.
                // This is on the error path, so the allocation is irrelevant.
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

        // Walk progress: throttle to one callback per 100 files.
        let mut files_found = 0u64;
        let progress_library_id = library.id.clone();

        walker::walk_directory(&mut walker::WalkDirectoryParams {
            root: root_path,
            extensions,
            scanned_files: &mut scanned_files,
            seen: &mut seen,
            report: &mut report,
            // TV libraries keep the show/season shape: a non-season dir
            // below a show (Featurettes, Deleted Scenes, …) is not descended,
            // so it can never scaffold a fake show.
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

        // Map of (show_title, season_number) → SeasonId, built by parsing
        // filenames before the batch insert so items can carry season_id.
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
                // Known file — reappeared?
                if preload.missing_since.is_some() {
                    reappeared_ids.push(preload.id.clone());
                }
                // Changed?
                if preload.size != sf.size || preload.mtime != sf.mtime {
                    to_update.push((preload.id.clone(), sf.size, sf.mtime));
                } else {
                    report.files_skipped += 1;
                }
            } else {
                // New file.
                let (season_id, episode_number) = if library.r#type == LibraryType::Tv {
                    filename_parser::parse_filename(Path::new(&sf.db_path), &LibraryType::Tv)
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

        // Execute batch operations through the WriteActor (each is a single
        // WriteCommand — no direct pool writes).
        let wa = self.write_actor.as_ref().ok_or_else(|| {
            ScanError::DatabaseError(
                "write_actor not set — call with_write_actor() before running a scan".into(),
            )
        })?;

        let inserted = crate::models::media_item::insert_batch(wa, &to_insert)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        report.files_inserted = inserted as usize;

        // Difference between scanned new files and actual rows inserted = duplicates
        // (should be zero under normal operation, but INSERT OR IGNORE handles races).
        report.files_skipped += to_insert.len() - (inserted as usize);

        crate::models::media_item::update_size_mtime_batch(wa, &to_update)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        report.files_updated = to_update.len();

        crate::models::media_item::clear_missing_batch(wa, &reappeared_ids)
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

        crate::models::media_item::mark_missing_batch(wa, &missing_ids, now)
            .await
            .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
        report.files_marked_missing = missing_ids.len();

        // Publish the completion fact — the scan already happened.
        // Subscribers (search index, cache refresh, notifications) react
        // without the scanner knowing them.
        self.events
            .publish(&LibraryScanned {
                library_id: library.id.clone(),
                report: report.clone(),
            })
            .await;

        Ok(report)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{media_metadata, NewMediaMetadata};
    use crate::test_support;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::TempDir;

    /// Helper: create a library in the DB and return it.
    async fn create_library(
        handle: &crate::write_actor::WriteActorHandle,
        name: &str,
        r#type: LibraryType,
    ) -> Library {
        test_support::seed_library(handle, name, r#type, "").await
    }

    /// Helper: create a file at `path` with some content.
    fn touch(path: &Path) {
        fs::write(path, b"content").expect("write test file");
    }

    /// Helper: write content that produces a specific file size.
    fn touch_with_size(path: &Path, size: usize) {
        let content = vec![b'x'; size];
        fs::write(path, content).expect("write test file of size");
    }

    // Helper: assert no issues were recorded.
    fn assert_no_issues(report: &ScanReport) {
        assert!(
            report.issues.is_empty(),
            "expected no issues, got: {:?}",
            report.issues
        );
    }

    // ------------------------------------------------------------------
    // Domain events
    // ------------------------------------------------------------------

    /// Test subscriber that captures every `LibraryScanned` event it receives.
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

    // ------------------------------------------------------------------
    // Extension filtering
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn only_matching_extensions_are_inserted() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        // Matching extensions.
        touch(&dir.path().join("video.mp4"));
        touch(&dir.path().join("video.mkv"));
        // Non-matching extensions.
        touch(&dir.path().join("song.mp3"));
        touch(&dir.path().join("image.jpg"));
        // No extension.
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

    // ------------------------------------------------------------------
    // Hidden files / dotfiles
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn hidden_files_and_directories_are_skipped() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        // Visible file.
        touch(&dir.path().join("visible.mkv"));
        // Hidden file.
        touch(&dir.path().join(".hidden.mkv"));
        // Hidden directory with visible file inside.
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

    // ------------------------------------------------------------------
    // Idempotent second scan — change detection
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn second_scan_does_not_insert_duplicates() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("movie.mp4"));
        touch(&dir.path().join("movie.mkv"));

        // First scan — inserts both files.
        let report1 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 2);
        assert_eq!(report1.files_skipped, 0);

        // Second scan — both should be skipped (unchanged).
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

    // ------------------------------------------------------------------
    // Change detection — unchanged file produces no update
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn unchanged_file_produces_no_update() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        // First scan inserts.
        let report1 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 1);

        // Capture the item's updated_at from the DB.
        let item = crate::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id.clone(),
        )
        .await
        .expect("find item");
        let orig_updated_at = item.updated_at;

        // Small delay to ensure time advances.
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;

        // Second scan — file unchanged.
        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_skipped, 1);
        assert_eq!(report2.files_updated, 0);

        // Verify updated_at was NOT touched.
        let item_after = crate::models::media_item::find_by_path_and_library(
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

    // ------------------------------------------------------------------
    // Changed size/mtime gets updated; metadata untouched
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn changed_file_updates_size_mtime_without_touching_metadata() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        // First scan inserts.
        let report1 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 1);

        // Retrieve the item id.
        let item = crate::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id.clone(),
        )
        .await
        .expect("find item");

        // Insert a metadata row for this item (simulating a real match).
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

        // Simulate a re-encode: rewrite the file with different content.
        // We touch() again which changes mtime, and write more content for
        // a different size.
        touch_with_size(&movie_path, 2048);

        // Second scan — should detect change.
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

        // Verify the metadata row was not deleted or altered.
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

        // Verify the media_item size/mtime were updated.
        let item_after = crate::models::media_item::find_by_id(&pool, item.id)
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

    // ------------------------------------------------------------------
    // Unreadable directory
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn unreadable_directory_does_not_abort_scan() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        // Create a readable subdirectory with a file.
        let good_dir = dir.path().join("good");
        fs::create_dir(&good_dir).expect("create good dir");
        touch(&good_dir.join("movie.mkv"));

        // Create a subdirectory and make it unreadable.
        let bad_dir = dir.path().join("bad");
        fs::create_dir(&bad_dir).expect("create bad dir");
        touch(&bad_dir.join("lost.mkv"));
        // Remove read permission (works on Unix).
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

    // ------------------------------------------------------------------
    // Two libraries with overlapping directory structures
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn two_libraries_do_not_cross_contaminate() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib_a = create_library(&db.handle, "Movies A", LibraryType::Movie).await;
        let lib_b = create_library(&db.handle, "Movies B", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("shared.mkv"));

        // Both libraries scan the same directory.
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

        // Each library should have exactly one item.
        let items_a = crate::models::media_item::find_by_library_id(&pool, lib_a.id)
            .await
            .expect("items A");
        let items_b = crate::models::media_item::find_by_library_id(&pool, lib_b.id)
            .await
            .expect("items B");

        assert_eq!(items_a.len(), 1);
        assert_eq!(items_b.len(), 1);
        assert_ne!(
            items_a[0].id, items_b[0].id,
            "each library has its own media_item row"
        );
    }

    // ------------------------------------------------------------------
    // Missing file detection
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn removed_file_gets_missing_since_without_deleting_or_touching_metadata() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        // First scan inserts.
        ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");

        let item = crate::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id.clone(),
        )
        .await
        .expect("find item");

        // Add a metadata row to verify it survives.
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

        // Remove the file from disk.
        fs::remove_file(&movie_path).expect("remove file");

        // Second scan — should mark as missing.
        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_marked_missing, 1, "one file marked missing");
        assert_eq!(report2.files_inserted, 0, "no inserts");
        assert_eq!(report2.files_skipped, 0, "no skips");

        // Verify the media_item row is NOT deleted.
        let item_after = crate::models::media_item::find_by_id(&pool, item.id.clone())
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

    // ------------------------------------------------------------------
    // Reappeared file detection
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn reappeared_file_clears_missing_since() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        // First scan inserts.
        ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("first scan");

        // Remove the file.
        fs::remove_file(&movie_path).expect("remove file");

        // Second scan — marks as missing.
        let report2 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("second scan");
        assert_eq!(report2.files_marked_missing, 1);

        // Recreate the file with different content to guarantee changed
        // size/mtime vs the preloaded values.
        fs::write(&movie_path, b"new content, definitely different size")
            .expect("write reappeared file");

        // Third scan — should reappear.
        let report3 = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("third scan");
        assert_eq!(report3.files_reappeared, 1, "file reappeared");
        assert_eq!(report3.files_updated, 1, "size/mtime changed so updated");

        // Verify missing_since was cleared.
        let item = crate::models::media_item::find_by_path_and_library(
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

    // ------------------------------------------------------------------
    // Nonexistent root path
    // ------------------------------------------------------------------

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

    // ------------------------------------------------------------------
    // Root path is a file, not a directory
    // ------------------------------------------------------------------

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

    // ------------------------------------------------------------------
    // Symlink loop
    // ------------------------------------------------------------------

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

    // ------------------------------------------------------------------
    // Symlink to a directory as the only path to content
    // ------------------------------------------------------------------

    /// A symlink to a directory should be traversed, so files inside it
    /// are found. This is the common self-hoster pattern of symlinking
    /// a NAS mount or secondary drive into a library folder.
    #[tokio::test]
    async fn symlink_to_directory_is_traversed() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        // Actual content lives outside the library root.
        let real_dir = TempDir::new().expect("create real dir");
        touch(&real_dir.path().join("movie.mkv"));

        // Symlink from inside the library root to the external directory.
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

    // ------------------------------------------------------------------
    // TV hierarchy scaffold (Phase 1.5)
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn tv_scan_scaffolds_show_and_season() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        // Create a realistic TV structure: /tv/Example Title/s01/E01.mkv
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

        // Verify the show was created with original-case title.
        let shows = crate::models::tv_show::find_by_library_id(&pool, lib.id.clone())
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 1, "one show created");
        assert_eq!(shows[0].title, "Example Title", "title stored original-case");

        // Verify the season was created.
        let seasons = crate::models::tv_season::find_by_show_id(&pool, shows[0].id.clone())
            .await
            .expect("find seasons");
        assert_eq!(seasons.len(), 1, "one season created");
        assert_eq!(seasons[0].season_number, 1);

        // Verify the media item is linked to the season.
        let items = crate::models::media_item::find_by_library_id_paginated(
            &pool,
            &crate::models::media_item::FindPaginated {
                library_id: lib.id,
                offset: 0,
                limit: 10,
                sort: Default::default(),
            },
            None,
        )
        .await
        .expect("find items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].season_id, Some(seasons[0].id.clone()));
    }

    #[tokio::test]
    async fn tv_scan_deduplicates_show_across_seasons() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        // Two seasons of the same show.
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

        let shows = crate::models::tv_show::find_by_library_id(&pool, lib.id)
            .await
            .expect("find shows");
        assert_eq!(shows.len(), 1, "only one show row");

        let seasons = crate::models::tv_season::find_by_show_id(&pool, shows[0].id.clone())
            .await
            .expect("find seasons");
        assert_eq!(seasons.len(), 2, "two seasons");
        let nums: Vec<i64> = seasons.iter().map(|s| s.season_number).collect();
        assert!(nums.contains(&1));
        assert!(nums.contains(&2));
    }

    #[tokio::test]
    async fn tv_scan_ignores_extras_subtrees_under_a_show() {
        // A show holds only season dirs; anything else nested under it
        // (Featurettes/Deleted Scenes/Specials trees, or any other folder)
        // is not descended, so it can never scaffold a show from a folder
        // name — "Deleted Scenes" used to become a 39-episode fake show.
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "TV", LibraryType::Tv).await;
        let dir = TempDir::new().expect("create temp dir");

        let show = dir.path().join("Example Title (2013)");
        fs::create_dir_all(show.join("Season 01")).expect("create season");
        touch(&show.join("Season 01").join("Example Title S01E01.mkv"));
        touch(&show.join("Season 01").join("Example Title S01E02.mkv"));

        // Extras trees below the show — season-named folders INSIDE the
        // extras container included — plus a folder that is extras by
        // content, not by name ("Alternate Cuts").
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

        let shows = crate::models::tv_show::find_by_library_id(&pool, lib.id.clone())
            .await
            .expect("find shows");
        assert_eq!(
            shows.len(),
            1,
            "no fake 'Deleted Scenes' / 'Featurettes' / 'Specials' shows"
        );
        assert_eq!(shows[0].title, "Example Title");

        let items = crate::models::media_item::find_by_library_id_paginated(
            &pool,
            &crate::models::media_item::FindPaginated {
                library_id: lib.id,
                offset: 0,
                limit: 10,
                sort: Default::default(),
            },
            None,
        )
        .await
        .expect("find items");
        assert_eq!(items.len(), 2, "only the real episodes are inserted");
    }

    #[tokio::test]
    async fn tv_rescan_marks_previously_scaffolded_extras_items_missing() {
        // Installs scanned before the fix already hold the extras files as
        // items; the walker no longer sees them, so the rescan's "not seen
        // → missing" pass (built for file deletion) retires those rows.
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

        // Simulate the pre-fix scanner: the extras files already sit in the
        // DB as items (season-less rows are enough — the "not seen" pass
        // keys on the path).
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
        crate::models::media_item::insert_batch(&db.handle, &legacy)
            .await
            .expect("seed legacy extras rows");

        // Rescan with the fixed walker: only the real episode is seen; the
        // legacy extras rows are marked missing.
        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 1);
        assert_eq!(report.files_marked_missing, 3, "legacy extras rows retire");
        assert_no_issues(&report);

        let items = crate::models::media_item::find_by_library_id_paginated(
            &pool,
            &crate::models::media_item::FindPaginated {
                library_id: lib.id,
                offset: 0,
                limit: 10,
                sort: Default::default(),
            },
            None,
        )
        .await
        .expect("find items");
        let visible: Vec<_> = items.iter().filter(|i| i.missing_since.is_none()).collect();
        assert_eq!(visible.len(), 1, "only the real episode stays visible");
    }

    // ------------------------------------------------------------------
    // Library items sort order (Title / Year)
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn library_items_sort_by_title() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        // Create files that will get metadata titles in reverse order.
        touch(&dir.path().join("Zulu (2020).mkv"));
        touch(&dir.path().join("Alpha (2020).mkv"));
        touch(&dir.path().join("Mike (2020).mkv"));

        // Scan to create items.
        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan");
        assert_eq!(report.files_inserted, 3);

        // Give each item metadata with its title.
        let items = crate::models::media_item::find_by_library_id_paginated(
            &pool,
            &crate::models::media_item::FindPaginated {
                library_id: lib.id.clone(),
                offset: 0,
                limit: 10,
                sort: Default::default(),
            },
            None,
        )
        .await
        .expect("find items");

        let titles = ["Zulu", "Alpha", "Mike"];
        for (item, title) in items.iter().zip(titles.iter()) {
            let now = crate::util::now_secs().expect("now");
            test_support::insert_media_metadata(
                &db.handle,
                &crate::models::NewMediaMetadata::builder()
                    .media_item_id(item.id.clone())
                    .title(title.to_string())
                    .year(Some(2020))
                    .runtime(None)
                    .overview(None)
                    .poster_url(None)
                    .provider_id(None)
                    .provider(None)
                    .release_date(None)
                    .vote_average(None)
                    .vote_count(None)
                    .created_at(now)
                    .updated_at(now)
                    .build()
                    .expect("valid metadata"),
            )
            .await
            .expect("insert metadata");
        }

        // Query sorted by title.
        let sorted = crate::models::media_item::find_by_library_id_paginated(
            &pool,
            &crate::models::media_item::FindPaginated {
                library_id: lib.id,
                offset: 0,
                limit: 10,
                sort: crate::models::media_item::LibraryItemSort::Title,
            },
            None,
        )
        .await
        .expect("find sorted");

        assert_eq!(sorted.len(), 3);
        // Verify alphabetical order by looking up metadata for each item.
        let mut sorted_titles: Vec<String> = Vec::new();
        for item in &sorted {
            let meta = crate::models::media_metadata::find_by_media_item_id(&pool, item.id.clone())
                .await
                .expect("find metadata");
            sorted_titles.push(meta.title);
        }
        assert_eq!(sorted_titles, vec!["Alpha", "Mike", "Zulu"]);
    }

    #[tokio::test]
    async fn library_items_sort_by_year() {
        let db = test_support::test_db().await;
        let pool = db.pool.clone();
        let lib = create_library(&db.handle, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("Old (1999).mkv"));
        touch(&dir.path().join("New (2020).mkv"));
        touch(&dir.path().join("NoYear.mkv"));

        let report = ScannerService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .scan_library(&lib, dir.path())
            .await
            .expect("scan");
        assert_eq!(report.files_inserted, 3);

        let items = crate::models::media_item::find_by_library_id_paginated(
            &pool,
            &crate::models::media_item::FindPaginated {
                library_id: lib.id.clone(),
                offset: 0,
                limit: 10,
                sort: Default::default(),
            },
            None,
        )
        .await
        .expect("find items");

        let years = [Some(1999i64), Some(2020i64), None];
        for (item, year) in items.iter().zip(years.iter()) {
            let now = crate::util::now_secs().expect("now");
            test_support::insert_media_metadata(
                &db.handle,
                &crate::models::NewMediaMetadata::builder()
                    .media_item_id(item.id.clone())
                    .title(item.path.clone())
                    .year(*year)
                    .runtime(None)
                    .overview(None)
                    .poster_url(None)
                    .provider_id(None)
                    .provider(None)
                    .release_date(None)
                    .vote_average(None)
                    .vote_count(None)
                    .created_at(now)
                    .updated_at(now)
                    .build()
                    .expect("valid metadata"),
            )
            .await
            .expect("insert metadata");
        }

        let sorted = crate::models::media_item::find_by_library_id_paginated(
            &pool,
            &crate::models::media_item::FindPaginated {
                library_id: lib.id,
                offset: 0,
                limit: 10,
                sort: crate::models::media_item::LibraryItemSort::Year,
            },
            None,
        )
        .await
        .expect("find sorted");

        assert_eq!(sorted.len(), 3);
        let mut sorted_years: Vec<Option<i64>> = Vec::new();
        for item in &sorted {
            let meta = crate::models::media_metadata::find_by_media_item_id(&pool, item.id.clone())
                .await
                .expect("find metadata");
            sorted_years.push(meta.year);
        }
        assert_eq!(
            sorted_years,
            vec![Some(2020), Some(1999), None],
            "newest first, nulls last"
        );
    }
}
