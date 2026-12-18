//! Directory walker — private implementation module of the scanner.
//!
//! Walks the library root, filtering by extension and buffering `ScannedFile`
//! metadata in memory; no database I/O happens here, and `ScannerService` is the
//! only entry point.

use crate::scanner::service::{ScanIssue, ScanReport};
use mariner_db::models::LibraryType;
use mariner_naming::parse_season_from_dir;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v"];

const AUDIO_EXTENSIONS: &[&str] = &["mp3", "flac", "wav", "aac", "ogg", "wma", "m4a", "opus"];

pub(crate) fn matching_extensions(library_type: LibraryType) -> &'static [&'static str] {
    match library_type {
        LibraryType::Movie | LibraryType::Tv => VIDEO_EXTENSIONS,
        LibraryType::Music => AUDIO_EXTENSIONS,
        LibraryType::Other => &[],
    }
}

/// Case-insensitive; no allocation — `eq_ignore_ascii_case` compares in place.
fn has_matching_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.iter().any(|ext| e.eq_ignore_ascii_case(ext)))
}

/// Allocation-free byte probe on Unix; other platforms fall back to a lossy string.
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
// Two-phase types.
/// Minimal metadata buffered during the walk, then processed in bulk.
pub(crate) struct ScannedFile {
    /// Lookup key for the preloaded map: the file path as a String.
    pub(crate) db_path: String,
    pub(crate) size: i64,
    pub(crate) mtime: i64,
    /// Unix device id (NULL on platforms without inode identity).
    pub(crate) device_id: Option<i64>,
    /// Unix inode number within `device_id`.
    pub(crate) inode: Option<i64>,
}

/// Bundled parameters for [`walk_directory`].
pub(crate) struct WalkDirectoryParams<'a> {
    pub(crate) root: &'a Path,
    pub(crate) extensions: &'static [&'static str],
    pub(crate) scanned_files: &'a mut Vec<ScannedFile>,
    pub(crate) seen: &'a mut HashSet<String>,
    pub(crate) report: &'a mut ScanReport,
    /// TV libraries enforce the show/season shape: below the root only
    /// `Show/Season N/…` is descended.
    pub(crate) tv_layout: bool,
    /// Cooperative cancellation flag; checked before every directory entry.
    pub(crate) cancel: &'a AtomicBool,
    /// Called after every matching file; throttling is the caller's job.
    pub(crate) on_file_found: Option<Box<dyn FnMut() + Send>>,
}

/// Iterative DFS over the filesystem tree; a `Vec` stack avoids boxing recursive
/// async futures. Only symlinked directories are canonicalised — realpath costs a
/// stat per path component, which is painful over network filesystems.
pub(crate) async fn walk_directory(params: &mut WalkDirectoryParams<'_>) {
    let mut visited: HashSet<PathBuf> = HashSet::new();
    // Each stack entry carries its depth below the root (0 = the root itself);
    // the TV show/season shape is depth-relative.
    let mut stack: Vec<(PathBuf, usize)> = vec![(params.root.to_path_buf(), 0)];

    while let Some((dir, depth)) = stack.pop() {
        if params.cancel.load(Ordering::Relaxed) {
            return;
        }
        // Only symlinks need a canonical path: lstat is far cheaper than realpath.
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
            // Already visited — a symlink loop.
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
            if params.cancel.load(Ordering::Relaxed) {
                return;
            }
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

/// Bundled parameters for [`handle_entry`].
struct HandleEntryParams<'a> {
    entry: tokio::fs::DirEntry,
    depth: usize,
    stack: &'a mut Vec<(PathBuf, usize)>,
    extensions: &'a [&'a str],
    scanned_files: &'a mut Vec<ScannedFile>,
    seen: &'a mut HashSet<String>,
    report: &'a mut ScanReport,
    tv_layout: bool,
    on_file_found: Option<&'a mut Box<dyn FnMut() + Send>>,
}

/// Process one `DirEntry`, dispatching to directory or file handling. Uses the
/// readdir-cached `DirEntry::metadata` where possible to avoid a per-file stat.
async fn handle_entry(params: &mut HandleEntryParams<'_>) {
    let file_name = params.entry.file_name();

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

    // DirEntry::file_type does not follow symlinks, so resolve through the async
    // metadata call — sync Path::is_dir can block on network filesystems.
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
        // A non-season dir below a show (Featurettes, Deleted Scenes, …) is never
        // descended: its content is not episodes and must not scaffold a fake show.
        if params.tv_layout
            && params.depth >= 1
            && parse_season_from_dir(&file_name.to_string_lossy()).is_none()
        {
            return;
        }
        params.stack.push((path, params.depth + 1));
        return;
    }

    // Broken symlinks, device nodes, etc. are skipped.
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

    // Snapshot the readdir-cached metadata so handle_file avoids a second stat.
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
// File processing (collect-only — no DB I/O).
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

/// Collect one media file's metadata; it is buffered for bulk processing after
/// the walk, which decouples filesystem I/O from database I/O.
async fn handle_file(params: &mut HandleFileParams<'_, '_>) {
    if !has_matching_extension(params.path, params.extensions) {
        return;
    }

    params.report.files_found += 1;

    if let Some(cb) = params.on_file_found.as_mut() {
        cb();
    }

    let db_path = params.path.to_string_lossy().to_string();
    // Clone: `HashSet::insert` takes ownership, but `db_path` is also moved into
    // `ScannedFile`. ~2 MB on a 10k-file scan — acceptable at this throughput.
    params.seen.insert(db_path.clone());

    let metadata = match params.entry_metadata {
        // Clone: the result borrows the readdir buffer; `Metadata` is ~96 bytes.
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
    let (device_id, inode) = file_identity(&metadata);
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
        device_id,
        inode,
    });
}

/// `(device_id, inode)` on Unix; `(None, None)` where the platform has no
/// inode identity (Windows uses the exact size+mtime fallback for rows that
/// went missing in the same scan).
#[cfg(unix)]
fn file_identity(metadata: &std::fs::Metadata) -> (Option<i64>, Option<i64>) {
    use std::os::unix::fs::MetadataExt;
    match (i64::try_from(metadata.dev()), i64::try_from(metadata.ino())) {
        (Ok(device), Ok(inode)) => (Some(device), Some(inode)),
        _ => (None, None),
    }
}

#[cfg(not(unix))]
fn file_identity(_metadata: &std::fs::Metadata) -> (Option<i64>, Option<i64>) {
    (None, None)
}
