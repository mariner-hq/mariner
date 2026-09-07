//! Directory walker — private implementation module of the scanner.
//!
//! Walks the library root, filtering by extension and collecting
//! `ScannedFile` metadata into an in-memory buffer. No database I/O
//! happens here. This module is not part of the scanner's public API —
//! `ScannerService` is the only entry point.

use crate::filename_parser::parse_season_from_dir;
use crate::models::LibraryType;
use crate::scanner::service::{ScanIssue, ScanReport};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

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
pub(crate) fn matching_extensions(library_type: LibraryType) -> &'static [&'static str] {
    match library_type {
        LibraryType::Movie | LibraryType::Tv => VIDEO_EXTENSIONS,
        LibraryType::Music => AUDIO_EXTENSIONS,
        // `Other` libraries have no automatic extension matching.
        LibraryType::Other => &[],
    }
}

/// Check whether `path` has one of the given extensions (case-insensitive).
/// No allocation — `eq_ignore_ascii_case` compares in place.
fn has_matching_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.iter().any(|ext| e.eq_ignore_ascii_case(ext)))
}

/// Whether a file name is hidden (starts with '.'). Allocation-free on Unix
/// (byte probe); the lossy-string fallback preserves the old behavior on
/// other platforms for non-UTF-8 names.
#[cfg(unix)]
fn is_hidden(file_name: &std::ffi::OsStr) -> bool {
    use std::os::unix::ffi::OsStrExt;
    file_name.as_bytes().first() == Some(&b'.')
}

#[cfg(not(unix))]
fn is_hidden(file_name: &std::ffi::OsStr) -> bool {
    file_name.to_string_lossy().starts_with('.')
}

fn record_issue(report: &mut ScanReport, path: &Path, message: String) {
    report.issues.push(ScanIssue {
        path: path.to_string_lossy().to_string(),
        message,
    });
}
// ---------------------------------------------------------------------------
// Two-phase types
// ---------------------------------------------------------------------------

/// Minimal metadata collected for each file found during a scan.
/// Buffered in-memory during the walk, then processed in bulk.
pub(crate) struct ScannedFile {
    /// The key used for preloaded-HashMap lookup (the file's path as a String).
    pub(crate) db_path: String,
    /// File size in bytes.
    pub(crate) size: i64,
    /// Modification time as Unix epoch seconds.
    pub(crate) mtime: i64,
}

// ---------------------------------------------------------------------------
// Directory walk
// ---------------------------------------------------------------------------

/// Bundled parameters for [`walk_directory`].
pub(crate) struct WalkDirectoryParams<'a> {
    pub(crate) root: &'a Path,
    pub(crate) extensions: &'static [&'static str],
    pub(crate) scanned_files: &'a mut Vec<ScannedFile>,
    pub(crate) seen: &'a mut HashSet<String>,
    pub(crate) report: &'a mut ScanReport,
    /// TV libraries enforce the show/season shape: the only structure below
    /// the root is `Show/Season N/…`, so directories at depth ≥ 2 that are not
    /// season dirs are not descended (see [`handle_entry`]).
    pub(crate) tv_layout: bool,
    /// Invoked after every file with a matching extension is found.
    /// The scanner uses it to publish walk progress; throttling is the
    /// caller's job. `None` when no progress reporting is wanted.
    pub(crate) on_file_found: Option<Box<dyn FnMut() + Send>>,
}

/// Iterative DFS over the filesystem tree. Uses a `Vec`-based stack to
/// avoid the boxing overhead of recursive async functions, and tracks
/// canonicalised paths for symlink-only directories to detect loops.
///
/// For regular (non-symlink) directories we skip the expensive
/// `tokio::fs::canonicalize` call — it walks every path component with
/// individual stat syscalls, which is painful over network filesystems.
pub(crate) async fn walk_directory(params: &mut WalkDirectoryParams<'_>) {
    let mut visited: HashSet<PathBuf> = HashSet::new();
    // Each stack entry carries its depth below the library root (0 = the
    // root itself) — the TV show/season shape is depth-relative.
    let mut stack: Vec<(PathBuf, usize)> = vec![(params.root.to_path_buf(), 0)];

    while let Some((dir, depth)) = stack.pop() {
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
                depth,
                stack: &mut stack,
                extensions: params.extensions,
                scanned_files: params.scanned_files,
                seen: params.seen,
                report: params.report,
                tv_layout: params.tv_layout,
                on_file_found: params.on_file_found.as_mut(),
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
    /// Depth of the directory being listed (0 = the library root).
    depth: usize,
    stack: &'a mut Vec<(PathBuf, usize)>,
    extensions: &'a [&'a str],
    scanned_files: &'a mut Vec<ScannedFile>,
    seen: &'a mut HashSet<String>,
    report: &'a mut ScanReport,
    tv_layout: bool,
    on_file_found: Option<&'a mut Box<dyn FnMut() + Send>>,
}

/// Process one `DirEntry`, dispatching to directory or file handling.
///
/// Uses `DirEntry::metadata()` (cached from `readdir` on Linux) when
/// possible to avoid a redundant per-file stat syscall in `handle_file`.
async fn handle_entry(params: &mut HandleEntryParams<'_>) {
    let file_name = params.entry.file_name();

    // Skip hidden files/directories (names starting with '.').
    if is_hidden(&file_name) {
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
    // async — sync Path::is_dir()/is_file() can block on network
    // filesystems.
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
        // A show lives directly under the root and holds season dirs; a
        // non-season dir at depth ≥ 2 (Featurettes, Deleted Scenes, …) is
        // never descended — its content is not episodes and must not
        // scaffold a fake show.
        if params.tv_layout
            && params.depth >= 1
            && parse_season_from_dir(&file_name.to_string_lossy()).is_none()
        {
            return;
        }
        params.stack.push((path, params.depth + 1));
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
        on_file_found: params.on_file_found.as_deref_mut(),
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
    on_file_found: Option<&'a mut Box<dyn FnMut() + Send>>,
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

    if let Some(cb) = params.on_file_found.as_mut() {
        cb();
    }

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
