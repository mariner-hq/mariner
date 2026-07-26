//! Filesystem scanner engine — walks library root paths and populates `media_items`.
//!
//! MAR-004: First-scan-only insert of new files.
//! MAR-005: Incremental rescans — change detection, missing-file marking,
//!          reappearance detection. All additive on top of MAR-004.

use crate::models::{Library, LibraryType, NewMediaItem, ScanPreload};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use thiserror::Error;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Errors from the scanner engine.
#[derive(Error, Debug)]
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanIssue {
    /// The filesystem path (or directory) that triggered the issue.
    pub path: String,
    /// Human-readable description of the failure.
    pub message: String,
}

/// Summary of a library scan operation.
#[derive(Debug, Clone, PartialEq, Eq)]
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

// ---------------------------------------------------------------------------
// Extension lists
// ---------------------------------------------------------------------------

/// Video file extensions recognised for `Movie` and `Tv` libraries.
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v"];

/// Audio file extensions recognised for `Music` libraries.
const AUDIO_EXTENSIONS: &[&str] = &["mp3", "flac", "wav", "aac", "ogg", "wma", "m4a", "opus"];

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Return the list of file extensions that match the given library type.
fn matching_extensions(library_type: LibraryType) -> &'static [&'static str] {
    match library_type {
        LibraryType::Movie | LibraryType::Tv => VIDEO_EXTENSIONS,
        LibraryType::Music => AUDIO_EXTENSIONS,
        // `Other` libraries have no automatic extension matching.
        LibraryType::Other => &[],
    }
}

/// Check whether `path` has one of the given extensions (case-insensitive).
fn has_matching_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| extensions.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Produce the current Unix time in seconds, or a `ScanError::DatabaseError`
/// if the system clock is before the epoch (practically impossible).
fn now_secs() -> Result<i64, ScanError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .map_err(|e| ScanError::DatabaseError(format!("system clock error: {e}")))
}

fn record_issue(report: &mut ScanReport, path: &Path, message: String) {
    report.issues.push(ScanIssue {
        path: path.to_string_lossy().to_string(),
        message,
    });
}

// ---------------------------------------------------------------------------
// Preload
// ---------------------------------------------------------------------------

/// Preload scan data for a library into a `HashMap<String, ScanPreload>` keyed
/// by path. This avoids doing one `SELECT` per file during the walk.
async fn preload_scan_data(
    pool: &SqlitePool,
    library_id: i64,
) -> Result<HashMap<String, ScanPreload>, ScanError> {
    let rows = crate::models::media_item::find_scan_preload_by_library_id(pool, library_id)
        .await
        .map_err(|e| ScanError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().map(|r| (r.path.clone(), r)).collect())
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// Scan a library's root path, inserting new files and detecting changes.
///
/// MAR-005 behaviour on top of MAR-004:
/// - Files already known with unchanged size/mtime are skipped (counted).
/// - Files whose size or mtime changed are updated in place (`files_updated`).
///   Their `media_metadata` rows are **not** touched.
/// - Previously-known files not found on disk get `missing_since` set
///   (`files_marked_missing`). They are **not** deleted (ADR-011).
/// - Files previously marked missing that reappear have `missing_since`
///   cleared (`files_reappeared`).
///
/// A single unreadable file or directory does not abort the whole scan —
/// issues accumulate in the returned `ScanReport`.
///
/// TODO(MAR-013): The directory walk uses blocking `std::fs` calls inside an
/// `async fn`. Wrap the traversal in `tokio::task::spawn_blocking` before the
/// Axum server goes live to avoid starving worker threads during large scans.
pub async fn scan_library(
    library: &Library,
    root_path: &Path,
    pool: &SqlitePool,
) -> Result<ScanReport, ScanError> {
    // Validate the root path exists and is a directory.
    if !root_path.exists() {
        return Err(ScanError::InvalidLibraryPath {
            library_name: library.name.clone(),
            path: root_path.to_string_lossy().to_string(),
            reason: "does not exist".to_owned(),
        });
    }
    if !root_path.is_dir() {
        return Err(ScanError::InvalidLibraryPath {
            library_name: library.name.clone(),
            path: root_path.to_string_lossy().to_string(),
            reason: "not a directory".to_owned(),
        });
    }

    let extensions = matching_extensions(library.r#type);
    let preloaded = preload_scan_data(pool, library.id).await?;

    let mut report = ScanReport {
        files_found: 0,
        files_inserted: 0,
        files_skipped: 0,
        files_updated: 0,
        files_marked_missing: 0,
        files_reappeared: 0,
        issues: Vec::new(),
    };

    // Track which preloaded paths were actually seen on disk during the walk.
    let mut seen: HashSet<String> = HashSet::new();

    walk_directory(
        root_path,
        library,
        pool,
        extensions,
        &preloaded,
        &mut seen,
        &mut report,
    )
    .await;

    // After the walk: any preloaded path NOT seen is now missing.
    for (path, preload) in &preloaded {
        if !seen.contains(path) && preload.missing_since.is_none() {
            match mark_item_missing(pool, preload.id, &mut report).await {
                Ok(()) => {}
                Err(e) => record_issue(
                    &mut report,
                    Path::new(path),
                    format!("failed to mark missing: {e}"),
                ),
            }
        }
    }

    Ok(report)
}

/// Mark a single media item as missing and increment the report counter.
async fn mark_item_missing(
    pool: &SqlitePool,
    id: i64,
    report: &mut ScanReport,
) -> Result<(), ScanError> {
    let now = now_secs()?;
    crate::models::media_item::mark_missing(pool, id, now)
        .await
        .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
    report.files_marked_missing += 1;
    Ok(())
}

// ---------------------------------------------------------------------------
// Directory walk
// ---------------------------------------------------------------------------

/// Iterative DFS over the filesystem tree.  Uses a `Vec`-based stack to
/// avoid the boxing overhead of recursive async functions, and tracks
/// canonicalised paths in a `HashSet` to detect symlink loops.
async fn walk_directory(
    root: &Path,
    library: &Library,
    pool: &SqlitePool,
    extensions: &'static [&'static str],
    preloaded: &HashMap<String, ScanPreload>,
    seen: &mut HashSet<String>,
    report: &mut ScanReport,
) {
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        // Canonicalise to detect symlink loops.
        let canonical = match std::fs::canonicalize(&dir) {
            Ok(c) => c,
            Err(e) => {
                record_issue(report, &dir, format!("cannot resolve path: {}", e));
                continue;
            }
        };

        if !visited.insert(canonical) {
            // Already visited — symlink loop.
            continue;
        }

        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                record_issue(report, &dir, format!("cannot read directory: {}", e));
                continue;
            }
        };

        for entry_result in entries {
            let entry = match entry_result {
                Ok(e) => e,
                Err(e) => {
                    record_issue(report, &dir, format!("error reading entry: {}", e));
                    continue;
                }
            };

            handle_entry(
                entry, &mut stack, library, pool, extensions, preloaded, seen, report,
            )
            .await;
        }
    }
}

// ---------------------------------------------------------------------------
// Entry handling
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
/// Process one `DirEntry`, dispatching to directory or file handling.
async fn handle_entry(
    entry: std::fs::DirEntry,
    stack: &mut Vec<PathBuf>,
    library: &Library,
    pool: &SqlitePool,
    extensions: &[&str],
    preloaded: &HashMap<String, ScanPreload>,
    seen: &mut HashSet<String>,
    report: &mut ScanReport,
) {
    let file_name = entry.file_name();

    // Skip hidden files/directories (names starting with '.').
    if file_name.to_string_lossy().starts_with('.') {
        return;
    }

    let file_type = match entry.file_type() {
        Ok(ft) => ft,
        Err(e) => {
            record_issue(
                report,
                &entry.path(),
                format!("cannot determine file type: {}", e),
            );
            return;
        }
    };

    let path = entry.path();

    // Determine whether this entry is a directory, following symlinks.
    // DirEntry::file_type() does not follow symlinks, so a symlink to a
    // directory reports is_symlink() == true with is_dir() == false.
    // path.is_dir() does follow symlinks — use it as the fallback.
    let is_dir = if file_type.is_dir() {
        true
    } else if file_type.is_symlink() {
        path.is_dir()
    } else {
        false
    };

    if is_dir {
        stack.push(path);
        return;
    }

    // Only process as a media file if it's a regular file or a symlink
    // to a regular file. Broken symlinks, device nodes, etc. are skipped.
    if !file_type.is_file() && !(file_type.is_symlink() && path.is_file()) {
        return;
    }

    handle_file(&path, library, pool, extensions, preloaded, seen, report).await;
}

// ---------------------------------------------------------------------------
// File processing
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
/// Handle a single media file: extension check, metadata read, DB upsert.
async fn handle_file(
    path: &Path,
    library: &Library,
    pool: &SqlitePool,
    extensions: &[&str],
    preloaded: &HashMap<String, ScanPreload>,
    seen: &mut HashSet<String>,
    report: &mut ScanReport,
) {
    // Extension check.
    if !has_matching_extension(path, extensions) {
        return;
    }

    report.files_found += 1;

    let db_path = path.to_string_lossy().to_string();
    seen.insert(db_path.clone());

    // Read file metadata (size, mtime).
    let metadata = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) => {
            record_issue(report, path, format!("cannot read metadata: {}", e));
            return;
        }
    };

    let size = metadata.len() as i64;
    let mtime = match metadata.modified() {
        Ok(time) => match time.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => {
                record_issue(
                    report,
                    path,
                    format!("cannot convert modification time: {}", e),
                );
                return;
            }
        },
        Err(e) => {
            record_issue(
                report,
                path,
                format!("cannot read modification time: {}", e),
            );
            return;
        }
    };

    // Check if the file is already known in the database.
    if let Some(preload) = preloaded.get(&db_path) {
        // File reappeared — clear missing_since.
        if preload.missing_since.is_some() {
            match crate::models::media_item::clear_missing(pool, preload.id).await {
                Ok(_) => report.files_reappeared += 1,
                Err(e) => {
                    record_issue(report, path, format!("failed to clear missing_since: {e}"));
                    return;
                }
            }
        }

        // Compare size/mtime — update only if changed.
        if preload.size == size && preload.mtime == mtime {
            report.files_skipped += 1;
        } else {
            match crate::models::media_item::update_size_mtime(pool, preload.id, size, mtime).await
            {
                Ok(_) => report.files_updated += 1,
                Err(e) => {
                    record_issue(report, path, format!("failed to update size/mtime: {e}"));
                }
            }
        }
        return;
    }

    // New file — insert.
    let now = match now_secs() {
        Ok(n) => n,
        Err(e) => {
            record_issue(report, path, format!("clock error: {}", e));
            return;
        }
    };

    let new_item = NewMediaItem {
        library_id: library.id,
        path: db_path,
        size,
        mtime,
        created_at: now,
        updated_at: now,
    };

    match crate::models::media_item::insert(pool, &new_item).await {
        Ok(_) => report.files_inserted += 1,
        Err(e) => {
            // Handle a UNIQUE constraint race (check-then-insert with a
            // concurrent scanner). The model layer surfaces constraint
            // violations as a string-keyed DatabaseError rather than a
            // typed Duplicate variant; string-matching is pragmatic here
            // — the preloaded-HashMap guard means this path is reached
            // only under genuine concurrency.
            let msg = e.to_string().to_lowercase();
            if msg.contains("unique") || msg.contains("constraint") {
                report.files_skipped += 1;
            } else {
                record_issue(report, path, format!("database error inserting: {}", e));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{library, media_metadata, NewLibrary, NewMediaMetadata};
    use crate::test_support;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::TempDir;

    /// Helper: create a library in the DB and return it.
    async fn create_library(pool: &SqlitePool, name: &str, r#type: LibraryType) -> Library {
        let t = test_support::now_secs();
        library::insert(
            pool,
            &NewLibrary {
                name: name.to_owned(),
                r#type,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert library")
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
    // Extension filtering
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn only_matching_extensions_are_inserted() {
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        // Matching extensions.
        touch(&dir.path().join("video.mp4"));
        touch(&dir.path().join("video.mkv"));
        // Non-matching extensions.
        touch(&dir.path().join("song.mp3"));
        touch(&dir.path().join("image.jpg"));
        // No extension.
        touch(&dir.path().join("README"));

        let report = scan_library(&lib, dir.path(), &pool)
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
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Music", LibraryType::Music).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("track.mp3"));
        touch(&dir.path().join("track.flac"));
        touch(&dir.path().join("video.mp4")); // Should be ignored.
        touch(&dir.path().join("doc.pdf")); // Should be ignored.

        let report = scan_library(&lib, dir.path(), &pool)
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 2);
        assert_eq!(report.files_inserted, 2);
        assert_no_issues(&report);
    }

    #[tokio::test]
    async fn other_library_inserts_nothing() {
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Other", LibraryType::Other).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("anything.mp4"));
        touch(&dir.path().join("data.bin"));

        let report = scan_library(&lib, dir.path(), &pool)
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
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        // Visible file.
        touch(&dir.path().join("visible.mkv"));
        // Hidden file.
        touch(&dir.path().join(".hidden.mkv"));
        // Hidden directory with visible file inside.
        let hidden_dir = dir.path().join(".subdir");
        fs::create_dir(&hidden_dir).expect("create hidden dir");
        touch(&hidden_dir.join("inside.mkv"));

        let report = scan_library(&lib, dir.path(), &pool)
            .await
            .expect("scan should succeed");

        assert_eq!(report.files_found, 1, "only the visible file");
        assert_eq!(report.files_inserted, 1);
        assert_no_issues(&report);
    }

    // ------------------------------------------------------------------
    // Idempotent second scan — MAR-005 change detection
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn second_scan_does_not_insert_duplicates() {
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("movie.mp4"));
        touch(&dir.path().join("movie.mkv"));

        // First scan — inserts both files.
        let report1 = scan_library(&lib, dir.path(), &pool)
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 2);
        assert_eq!(report1.files_skipped, 0);

        // Second scan — both should be skipped (unchanged).
        let report2 = scan_library(&lib, dir.path(), &pool)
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
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        // First scan inserts.
        let report1 = scan_library(&lib, dir.path(), &pool)
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 1);

        // Capture the item's updated_at from the DB.
        let item = crate::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id,
        )
        .await
        .expect("find item");
        let orig_updated_at = item.updated_at;

        // Small delay to ensure time advances.
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;

        // Second scan — file unchanged.
        let report2 = scan_library(&lib, dir.path(), &pool)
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
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        // First scan inserts.
        let report1 = scan_library(&lib, dir.path(), &pool)
            .await
            .expect("first scan");
        assert_eq!(report1.files_inserted, 1);

        // Retrieve the item id.
        let item = crate::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id,
        )
        .await
        .expect("find item");

        // Insert a metadata row for this item (simulating a real match).
        let t = test_support::now_secs();
        let meta = media_metadata::insert(
            &pool,
            &NewMediaMetadata {
                media_item_id: item.id,
                title: "Example Title".to_owned(),
                year: Some(1999),
                runtime: Some(136),
                overview: Some(
                    "A computer hacker learns about the true nature of reality.".to_owned(),
                ),
                poster_url: Some("http://example.com/example_title.jpg".to_owned()),
                provider: Some("tmdb".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert metadata");

        // Simulate a re-encode: rewrite the file with different content.
        // We touch() again which changes mtime, and write more content for
        // a different size.
        touch_with_size(&movie_path, 2048);

        // Second scan — should detect change.
        let report2 = scan_library(&lib, dir.path(), &pool)
            .await
            .expect("second scan");
        assert_eq!(
            report2.files_updated, 1,
            "file should be flagged as updated"
        );
        assert_eq!(report2.files_skipped, 0, "no skips");
        assert_eq!(report2.files_inserted, 0, "no inserts");

        // Verify the metadata row was not deleted or altered.
        let meta_after = media_metadata::find_by_media_item_id(&pool, item.id)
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
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;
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

        let report = scan_library(&lib, dir.path(), &pool)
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
        let pool = test_support::test_pool().await;
        let lib_a = create_library(&pool, "Movies A", LibraryType::Movie).await;
        let lib_b = create_library(&pool, "Movies B", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        touch(&dir.path().join("shared.mkv"));

        // Both libraries scan the same directory.
        let report_a = scan_library(&lib_a, dir.path(), &pool)
            .await
            .expect("scan A");
        let report_b = scan_library(&lib_b, dir.path(), &pool)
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
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        // First scan inserts.
        scan_library(&lib, dir.path(), &pool)
            .await
            .expect("first scan");

        let item = crate::models::media_item::find_by_path_and_library(
            &pool,
            &movie_path.to_string_lossy(),
            lib.id,
        )
        .await
        .expect("find item");

        // Add a metadata row to verify it survives.
        let t = test_support::now_secs();
        media_metadata::insert(
            &pool,
            &NewMediaMetadata {
                media_item_id: item.id,
                title: "Deleted Movie".to_owned(),
                year: Some(2000),
                runtime: None,
                overview: None,
                poster_url: None,
                provider: Some("tmdb".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert metadata");

        // Remove the file from disk.
        fs::remove_file(&movie_path).expect("remove file");

        // Second scan — should mark as missing.
        let report2 = scan_library(&lib, dir.path(), &pool)
            .await
            .expect("second scan");
        assert_eq!(report2.files_marked_missing, 1, "one file marked missing");
        assert_eq!(report2.files_inserted, 0, "no inserts");
        assert_eq!(report2.files_skipped, 0, "no skips");

        // Verify the media_item row is NOT deleted.
        let item_after = crate::models::media_item::find_by_id(&pool, item.id)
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
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let movie_path = dir.path().join("movie.mp4");
        touch(&movie_path);

        // First scan inserts.
        scan_library(&lib, dir.path(), &pool)
            .await
            .expect("first scan");

        // Remove the file.
        fs::remove_file(&movie_path).expect("remove file");

        // Second scan — marks as missing.
        let report2 = scan_library(&lib, dir.path(), &pool)
            .await
            .expect("second scan");
        assert_eq!(report2.files_marked_missing, 1);

        // Recreate the file with different content to guarantee changed
        // size/mtime vs the preloaded values.
        fs::write(&movie_path, b"new content, definitely different size")
            .expect("write reappeared file");

        // Third scan — should reappear.
        let report3 = scan_library(&lib, dir.path(), &pool)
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
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;

        let err = scan_library(&lib, Path::new("/this/path/does/not/exist"), &pool)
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
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");
        let file_path = dir.path().join("not_a_dir.mkv");
        touch(&file_path);

        let err = scan_library(&lib, &file_path, &pool)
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
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::create_dir(&a).expect("create dir a");
        fs::create_dir(&b).expect("create dir b");

        touch(&a.join("movie.mkv"));

        // a -> b -> a creates a loop.
        symlink(&b, a.join("link_to_b")).expect("symlink a -> b");
        symlink(&a, b.join("link_to_a")).expect("symlink b -> a");

        let report = scan_library(&lib, dir.path(), &pool)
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
        let pool = test_support::test_pool().await;
        let lib = create_library(&pool, "Movies", LibraryType::Movie).await;
        let dir = TempDir::new().expect("create temp dir");

        // Actual content lives outside the library root.
        let real_dir = TempDir::new().expect("create real dir");
        touch(&real_dir.path().join("movie.mkv"));

        // Symlink from inside the library root to the external directory.
        let link_name = dir.path().join("nas_mount");
        symlink(real_dir.path(), &link_name).expect("symlink to real dir");

        let report = scan_library(&lib, dir.path(), &pool)
            .await
            .expect("scan should succeed");

        assert_eq!(
            report.files_found, 1,
            "file inside symlinked directory should be found"
        );
        assert_eq!(report.files_inserted, 1);
        assert_no_issues(&report);
    }
}
