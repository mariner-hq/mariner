//! Filesystem scanner engine — walks library root paths and populates `media_items`.
//!
//! MAR-004 first-scan-only. Discovers new files, records them.
//! Does NOT detect changes to already-known files (MAR-005).
//! Does NOT delete rows for files no longer on disk (MAR-005).
//! No metadata fetching (MAR-006+).

use crate::models::{Library, LibraryType, NewMediaItem};
use sqlx::SqlitePool;
use std::collections::HashSet;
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
    /// Files already present in `media_items` (same `library_id` + `path`).
    pub files_skipped: usize,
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
// Preload existing paths
// ---------------------------------------------------------------------------

/// Bulk-load all known paths for a library into a `HashSet`.
/// This avoids doing one `SELECT` per file during the walk.
async fn preload_existing_paths(
    pool: &SqlitePool,
    library_id: i64,
) -> Result<HashSet<String>, ScanError> {
    let paths = crate::models::media_item::find_paths_by_library_id(pool, library_id)
        .await
        .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
    Ok(paths.into_iter().collect())
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// Scan a library's root path and insert newly discovered media items.
///
/// This is a first-scan-only pass:
/// - Files already in `media_items` (same `library_id` + `path`) are skipped.
/// - Files that no longer exist on disk are NOT removed (see MAR-005).
/// - A single unreadable file or directory does not abort the whole scan —
///   issues accumulate in the returned `ScanReport`.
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
    let existing_paths = preload_existing_paths(pool, library.id).await?;

    let mut report = ScanReport {
        files_found: 0,
        files_inserted: 0,
        files_skipped: 0,
        issues: Vec::new(),
    };

    walk_directory(
        root_path,
        library,
        pool,
        extensions,
        &existing_paths,
        &mut report,
    )
    .await;

    Ok(report)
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
    existing_paths: &HashSet<String>,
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
                entry,
                &mut stack,
                library,
                pool,
                extensions,
                existing_paths,
                report,
            )
            .await;
        }
    }
}

// ---------------------------------------------------------------------------
// Entry handling
// ---------------------------------------------------------------------------

/// Process one `DirEntry`, dispatching to directory or file handling.
async fn handle_entry(
    entry: std::fs::DirEntry,
    stack: &mut Vec<PathBuf>,
    library: &Library,
    pool: &SqlitePool,
    extensions: &[&str],
    existing_paths: &HashSet<String>,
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

    handle_file(&path, library, pool, extensions, existing_paths, report).await;
}

// ---------------------------------------------------------------------------
// File processing
// ---------------------------------------------------------------------------

/// Handle a single media file: extension check, metadata read, DB insert.
async fn handle_file(
    path: &Path,
    library: &Library,
    pool: &SqlitePool,
    extensions: &[&str],
    existing_paths: &HashSet<String>,
    report: &mut ScanReport,
) {
    // Extension check.
    if !has_matching_extension(path, extensions) {
        return;
    }

    report.files_found += 1;

    let db_path = path.to_string_lossy().to_string();

    // Skip if already known (preloaded HashSet).
    if existing_paths.contains(&db_path) {
        report.files_skipped += 1;
        return;
    }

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
            // — the preloaded-HashSet guard means this path is reached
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
    use crate::models::{library, NewLibrary};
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
    // Idempotent second scan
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

        // Second scan — both should be skipped.
        let report2 = scan_library(&lib, dir.path(), &pool)
            .await
            .expect("second scan");
        assert_eq!(report2.files_found, 2, "both still found on disk");
        assert_eq!(report2.files_inserted, 0, "no new inserts");
        assert_eq!(report2.files_skipped, 2, "both already in DB");
        assert_no_issues(&report2);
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
