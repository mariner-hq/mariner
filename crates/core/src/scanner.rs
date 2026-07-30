//! Filesystem scanner engine — walks library root paths and populates `media_items`.
//!
//! MAR-004: First-scan-only insert of new files.
//! MAR-005: Incremental rescans — change detection, missing-file marking,
//!          reappearance detection. All additive on top of MAR-004.
//!
//! # Async safety
//!
//! All filesystem I/O in the scanner uses `tokio::fs` (async) throughout —
//! `tokio::fs::read_dir`, `tokio::fs::symlink_metadata`, `tokio::fs::canonicalize`.
//! The scanner is ADR-016 compliant and safe to call from HTTP request handlers
//! (trigger-scan, scheduled rescan).
//!
//! The `mariner-bench` binary also calls `scan_library` from a `tokio::main`
//! context; the async I/O there is purely sequential (single bench thread) and
//! does not contend with other tasks.

use crate::models::{Library, LibraryType, NewMediaItem, ScanPreload};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use thiserror::Error;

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
/// Uses a **two-phase** approach:
/// 1. Walk the filesystem, collecting file metadata into an in-memory buffer.
/// 2. Process the buffer against the preloaded DB state in batched operations.
///
/// This decouples filesystem I/O from database I/O and allows bulk INSERT
/// within a single transaction — eliminating the per-row fsync overhead
/// that previously dominated first-scan time.
///
/// MAR-005 behaviour:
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
pub async fn scan_library(params: ScanLibraryParams<'_>) -> Result<ScanReport, ScanError> {
    // Validate the root path — `is_dir()` already implies existence.
    if !params.root_path.is_dir() {
        let reason = if params.root_path.exists() {
            "not a directory"
        } else {
            "does not exist"
        };
        return Err(ScanError::InvalidLibraryPath {
            // Clone: moving library name into the error variant by value.
            // This is on the error path, so the allocation is irrelevant.
            library_name: params.library.name.clone(),
            path: params.root_path.to_string_lossy().to_string(),
            reason: reason.to_owned(),
        });
    }

    let extensions = matching_extensions(params.library.r#type);
    let preloaded = preload_scan_data(params.pool, params.library.id).await?;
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

    let mut scanned_files: Vec<ScannedFile> = Vec::with_capacity(estimated_capacity);
    let mut seen: HashSet<String> = HashSet::with_capacity(estimated_capacity);

    walk_directory(&mut WalkDirectoryParams {
        root: params.root_path,
        extensions,
        scanned_files: &mut scanned_files,
        seen: &mut seen,
        report: &mut report,
    })
    .await;

    // ── Phase 2: batch-process collected files against DB state ──────────

    let now = now_secs()?;
    let mut to_insert: Vec<NewMediaItem> = Vec::with_capacity(scanned_files.len());
    let mut to_update: Vec<(i64, i64, i64)> = Vec::new(); // (id, size, mtime)
    let mut reappeared_ids: Vec<i64> = Vec::new();

    for sf in &scanned_files {
        if let Some(preload) = preloaded.get(&sf.db_path) {
            // Known file — reappeared?
            if preload.missing_since.is_some() {
                reappeared_ids.push(preload.id);
            }
            // Changed?
            if preload.size != sf.size || preload.mtime != sf.mtime {
                to_update.push((preload.id, sf.size, sf.mtime));
            } else {
                report.files_skipped += 1;
            }
        } else {
            // New file.
            to_insert.push(NewMediaItem {
                library_id: params.library.id,
                path: sf.db_path.clone(),
                size: sf.size,
                mtime: sf.mtime,
                season_id: None,
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: now,
                updated_at: now,
            });
        }
    }

    // Execute batch operations (each manages its own transaction).

    let inserted = crate::models::media_item::insert_batch(params.pool, &to_insert)
        .await
        .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
    report.files_inserted = inserted as usize;

    // Difference between scanned new files and actual rows inserted = duplicates
    // (should be zero under normal operation, but INSERT OR IGNORE handles races).
    report.files_skipped += to_insert.len() - (inserted as usize);

    crate::models::media_item::update_size_mtime_batch(params.pool, &to_update)
        .await
        .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
    report.files_updated = to_update.len();

    crate::models::media_item::clear_missing_batch(params.pool, &reappeared_ids)
        .await
        .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
    report.files_reappeared = reappeared_ids.len();

    // Mark files that were in the DB but NOT seen on disk.
    let mut missing_ids: Vec<i64> = Vec::new();
    for (path, preload) in &preloaded {
        if !seen.contains(path) && preload.missing_since.is_none() {
            missing_ids.push(preload.id);
        }
    }

    crate::models::media_item::mark_missing_batch(
        params.pool,
        crate::models::media_item::MarkMissingBatch {
            ids: &missing_ids,
            missing_since: now,
        },
    )
    .await
    .map_err(|e| ScanError::DatabaseError(e.to_string()))?;
    report.files_marked_missing = missing_ids.len();

    Ok(report)
}

/// Bundled parameters for [`scan_library`].
pub struct ScanLibraryParams<'a> {
    pub library: &'a Library,
    pub root_path: &'a Path,
    pub pool: &'a SqlitePool,
}

// ---------------------------------------------------------------------------
// Two-phase types
// ---------------------------------------------------------------------------

/// Minimal metadata collected for each file found during a scan.
/// Buffered in-memory during the walk, then processed in bulk.
struct ScannedFile {
    /// The key used for preloaded-HashMap lookup (the file's path as a String).
    db_path: String,
    /// File size in bytes.
    size: i64,
    /// Modification time as Unix epoch seconds.
    mtime: i64,
}

// ---------------------------------------------------------------------------
// Directory walk
// ---------------------------------------------------------------------------

/// Bundled parameters for [`walk_directory`].
struct WalkDirectoryParams<'a> {
    root: &'a Path,
    extensions: &'static [&'static str],
    scanned_files: &'a mut Vec<ScannedFile>,
    seen: &'a mut HashSet<String>,
    report: &'a mut ScanReport,
}

/// Iterative DFS over the filesystem tree. Uses a `Vec`-based stack to
/// avoid the boxing overhead of recursive async functions, and tracks
/// canonicalised paths for symlink-only directories to detect loops.
///
/// For regular (non-symlink) directories we skip the expensive
/// `tokio::fs::canonicalize` call — it walks every path component with
/// individual stat syscalls, which is painful over network filesystems.
async fn walk_directory(params: &mut WalkDirectoryParams<'_>) {
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut stack: Vec<PathBuf> = vec![params.root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        // Only resolve the canonical path if the directory is a symlink.
        // `symlink_metadata` is a single stat (lstat) — much cheaper than
        // `canonicalize` (realpath), especially over NFS/SMB.
        let is_symlink = tokio::fs::symlink_metadata(&dir)
            .await
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);

        let loop_key = if is_symlink {
            match tokio::fs::canonicalize(&dir).await {
                Ok(c) => c,
                Err(e) => {
                    record_issue(
                        params.report,
                        &dir,
                        format!("cannot resolve symlink: {}", e),
                    );
                    continue;
                }
            }
        } else {
            dir.clone()
        };

        if !visited.insert(loop_key) {
            // Already visited — symlink loop.
            continue;
        }

        let mut entries = match tokio::fs::read_dir(&dir).await {
            Ok(entries) => entries,
            Err(e) => {
                record_issue(params.report, &dir, format!("cannot read directory: {}", e));
                continue;
            }
        };

        loop {
            let entry = match entries.next_entry().await {
                Ok(Some(e)) => e,
                Ok(None) => break,
                Err(e) => {
                    record_issue(params.report, &dir, format!("error reading entry: {}", e));
                    continue;
                }
            };

            handle_entry(&mut HandleEntryParams {
                entry,
                stack: &mut stack,
                extensions: params.extensions,
                scanned_files: params.scanned_files,
                seen: params.seen,
                report: params.report,
            })
            .await;
        }
    }
}

// ---------------------------------------------------------------------------
// Entry handling
// ---------------------------------------------------------------------------

/// Bundled parameters for [`handle_entry`].
struct HandleEntryParams<'a> {
    entry: tokio::fs::DirEntry,
    stack: &'a mut Vec<PathBuf>,
    extensions: &'a [&'a str],
    scanned_files: &'a mut Vec<ScannedFile>,
    seen: &'a mut HashSet<String>,
    report: &'a mut ScanReport,
}

/// Process one `DirEntry`, dispatching to directory or file handling.
///
/// Uses `DirEntry::metadata()` (cached from `readdir` on Linux) when
/// possible to avoid a redundant per-file stat syscall in `handle_file`.
async fn handle_entry(params: &mut HandleEntryParams<'_>) {
    let file_name = params.entry.file_name();

    // Skip hidden files/directories (names starting with '.').
    if file_name.to_string_lossy().starts_with('.') {
        return;
    }

    let file_type = match params.entry.file_type().await {
        Ok(ft) => ft,
        Err(e) => {
            record_issue(
                params.report,
                &params.entry.path(),
                format!("cannot determine file type: {}", e),
            );
            return;
        }
    };

    let path = params.entry.path();

    // Determine whether this entry is a directory, following symlinks.
    // DirEntry::file_type() does not follow symlinks, so a symlink to a
    // directory reports is_symlink() == true with is_dir() == false.
    // Resolve via tokio::fs::metadata (async, follows symlinks) to stay
    // ADR-016 compliant — sync Path::is_dir()/is_file() can block on
    // network filesystems.
    let is_dir = if file_type.is_dir() {
        true
    } else if file_type.is_symlink() {
        tokio::fs::metadata(&path)
            .await
            .map(|m| m.is_dir())
            .unwrap_or(false)
    } else {
        false
    };

    if is_dir {
        params.stack.push(path);
        return;
    }

    // Only process as a media file if it's a regular file or a symlink
    // to a regular file. Broken symlinks, device nodes, etc. are skipped.
    let is_file = if file_type.is_file() {
        true
    } else if file_type.is_symlink() {
        tokio::fs::metadata(&path)
            .await
            .map(|m| m.is_file())
            .unwrap_or(false)
    } else {
        false
    };

    if !is_file {
        return;
    }

    // Snapshot the DirEntry metadata (cached from readdir on Linux).
    // Pass it to handle_file to avoid a redundant stat syscall.
    let entry_metadata = params.entry.metadata().await.ok();

    handle_file(&mut HandleFileParams {
        path: &path,
        entry_metadata: entry_metadata.as_ref(),
        extensions: params.extensions,
        scanned_files: params.scanned_files,
        seen: params.seen,
        report: params.report,
    })
    .await;
}

// ---------------------------------------------------------------------------
// File processing (collect-only — no DB I/O)
// ---------------------------------------------------------------------------

/// Bundled parameters for [`handle_file`].
struct HandleFileParams<'a, 'b> {
    path: &'a Path,
    entry_metadata: Option<&'b std::fs::Metadata>,
    extensions: &'a [&'a str],
    scanned_files: &'a mut Vec<ScannedFile>,
    seen: &'a mut HashSet<String>,
    report: &'a mut ScanReport,
}

/// Collect metadata for a single media file.
///
/// No database operations are performed here — the file metadata is
/// buffered in `scanned_files` and processed in bulk after the walk
/// completes. This decouples filesystem I/O from database I/O.
async fn handle_file(params: &mut HandleFileParams<'_, '_>) {
    // Extension check — skip non-media files early.
    if !has_matching_extension(params.path, params.extensions) {
        return;
    }

    params.report.files_found += 1;

    let db_path = params.path.to_string_lossy().to_string();
    // Clone: `HashSet::insert` takes ownership. We need `db_path` in both the
    // `seen` set (for change-detection below) and the `ScannedFile` struct
    // (pushed at the end of this function). The String is moved into
    // ScannedFile, so we clone for the set. On a 10k-file scan with
    // ~200-byte paths this costs ~2 MB — acceptable for the scanner's
    // throughput profile.
    params.seen.insert(db_path.clone());

    // Use the metadata cached from readdir if available, otherwise stat.
    let metadata = match params.entry_metadata {
        // Clone: the DirEntry::metadata() result borrows from the readdir
        // buffer, but we need to return the Metadata by value to escape
        // that scope. Metadata is ~96 bytes on Linux — cheap to clone.
        Some(m) => m.clone(),
        None => match tokio::fs::metadata(params.path).await {
            Ok(m) => m,
            Err(e) => {
                record_issue(
                    params.report,
                    params.path,
                    format!("cannot read metadata: {}", e),
                );
                return;
            }
        },
    };

    let size = metadata.len() as i64;
    let mtime = match metadata.modified() {
        Ok(time) => match time.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => {
                record_issue(
                    params.report,
                    params.path,
                    format!("cannot convert modification time: {}", e),
                );
                return;
            }
        },
        Err(e) => {
            record_issue(
                params.report,
                params.path,
                format!("cannot read modification time: {}", e),
            );
            return;
        }
    };

    params.scanned_files.push(ScannedFile {
        db_path,
        size,
        mtime,
    });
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

        let report = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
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

        let report = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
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

        let report = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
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

        let report = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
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
        let report1 = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
        .await
        .expect("first scan");
        assert_eq!(report1.files_inserted, 2);
        assert_eq!(report1.files_skipped, 0);

        // Second scan — both should be skipped (unchanged).
        let report2 = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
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
        let report1 = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
        .await
        .expect("first scan");
        assert_eq!(report1.files_inserted, 1);

        // Capture the item's updated_at from the DB.
        let item = crate::models::media_item::find_by_path_and_library(
            &pool,
            &crate::models::media_item::FindByPathAndLibrary {
                path: movie_path.to_string_lossy().to_string(),
                library_id: lib.id,
            },
        )
        .await
        .expect("find item");
        let orig_updated_at = item.updated_at;

        // Small delay to ensure time advances.
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;

        // Second scan — file unchanged.
        let report2 = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
        .await
        .expect("second scan");
        assert_eq!(report2.files_skipped, 1);
        assert_eq!(report2.files_updated, 0);

        // Verify updated_at was NOT touched.
        let item_after = crate::models::media_item::find_by_path_and_library(
            &pool,
            &crate::models::media_item::FindByPathAndLibrary {
                path: movie_path.to_string_lossy().to_string(),
                library_id: lib.id,
            },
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
        let report1 = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
        .await
        .expect("first scan");
        assert_eq!(report1.files_inserted, 1);

        // Retrieve the item id.
        let item = crate::models::media_item::find_by_path_and_library(
            &pool,
            &crate::models::media_item::FindByPathAndLibrary {
                path: movie_path.to_string_lossy().to_string(),
                library_id: lib.id,
            },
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
                provider_id: None,
                release_date: None,
                vote_average: None,
                vote_count: None,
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
        let report2 = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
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

        let report = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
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
        let report_a = scan_library(ScanLibraryParams {
            library: &lib_a,
            root_path: dir.path(),
            pool: &pool,
        })
        .await
        .expect("scan A");
        let report_b = scan_library(ScanLibraryParams {
            library: &lib_b,
            root_path: dir.path(),
            pool: &pool,
        })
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
        scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
        .await
        .expect("first scan");

        let item = crate::models::media_item::find_by_path_and_library(
            &pool,
            &crate::models::media_item::FindByPathAndLibrary {
                path: movie_path.to_string_lossy().to_string(),
                library_id: lib.id,
            },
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
                provider_id: None,
                release_date: None,
                vote_average: None,
                vote_count: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert metadata");

        // Remove the file from disk.
        fs::remove_file(&movie_path).expect("remove file");

        // Second scan — should mark as missing.
        let report2 = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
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
        scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
        .await
        .expect("first scan");

        // Remove the file.
        fs::remove_file(&movie_path).expect("remove file");

        // Second scan — marks as missing.
        let report2 = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
        .await
        .expect("second scan");
        assert_eq!(report2.files_marked_missing, 1);

        // Recreate the file with different content to guarantee changed
        // size/mtime vs the preloaded values.
        fs::write(&movie_path, b"new content, definitely different size")
            .expect("write reappeared file");

        // Third scan — should reappear.
        let report3 = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
        .await
        .expect("third scan");
        assert_eq!(report3.files_reappeared, 1, "file reappeared");
        assert_eq!(report3.files_updated, 1, "size/mtime changed so updated");

        // Verify missing_since was cleared.
        let item = crate::models::media_item::find_by_path_and_library(
            &pool,
            &crate::models::media_item::FindByPathAndLibrary {
                path: movie_path.to_string_lossy().to_string(),
                library_id: lib.id,
            },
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

        let err = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: Path::new("/this/path/does/not/exist"),
            pool: &pool,
        })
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

        let err = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: &file_path,
            pool: &pool,
        })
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

        let report = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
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

        let report = scan_library(ScanLibraryParams {
            library: &lib,
            root_path: dir.path(),
            pool: &pool,
        })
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
