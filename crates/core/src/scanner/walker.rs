//! Directory walker — private implementation module of the scanner.
//!
//! Walks the library root, filtering by extension and buffering `ScannedFile`
//! metadata in memory; no database I/O happens here, and `ScannerService` is the
//! only entry point.

use crate::scanner::service::{ScanError, ScanIssue, ScanReport};
use mariner_db::models::LibraryType;
use mariner_naming::parse_season_from_dir;
use std::collections::{HashMap, HashSet};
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

/// A failed iteration can hide unnamed children. A fully enumerated child
/// directory still proves absence within its own subtree.
#[derive(Default)]
pub(super) struct Coverage {
    pub seen: HashSet<String>,
    incomplete: HashSet<PathBuf>,
    enumerated: HashSet<PathBuf>,
    skipped_aliases: HashMap<PathBuf, PathBuf>,
}

impl Coverage {
    pub fn is_partial(&self) -> bool {
        !self.incomplete.is_empty()
    }

    pub fn indexed_aliases<'a>(
        &self,
        paths: impl Iterator<Item = &'a String>,
    ) -> HashMap<String, Vec<&'a String>> {
        let mut aliases = HashMap::new();
        if !self.skipped_aliases.is_empty() {
            for path in paths {
                if let Some(opened) = self.opened_alias(path)
                    && self.seen.contains(&opened)
                {
                    aliases.entry(opened).or_insert_with(Vec::new).push(path);
                }
            }
        }
        aliases
    }

    fn opened_alias(&self, path: &str) -> Option<String> {
        let path = Path::new(path);
        path.ancestors().find_map(|ancestor| {
            let opened = self.skipped_aliases.get(ancestor)?;
            let tail = path.strip_prefix(ancestor).ok()?;
            Some(opened.join(tail).to_string_lossy().into_owned())
        })
    }

    pub fn uncertain(&self, path: &str) -> bool {
        if self.incomplete.is_empty() && self.skipped_aliases.is_empty() {
            return false;
        }
        // Different native filenames can share the same persisted lossy key.
        // Do not let a readable alias overwrite an unverified identity.
        if path.contains(char::REPLACEMENT_CHARACTER)
            && Path::new(path)
                .ancestors()
                .any(|ancestor| self.incomplete.contains(ancestor))
        {
            return true;
        }
        if self.seen.contains(path) {
            return false;
        }
        for ancestor in Path::new(path).ancestors() {
            if self.incomplete.contains(ancestor) {
                return true;
            }
            if self.skipped_aliases.contains_key(ancestor) {
                return self.is_partial()
                    || self
                        .opened_alias(path)
                        .is_some_and(|p| self.seen.contains(&p));
            }
            if self.enumerated.contains(ancestor) {
                return false;
            }
        }
        false
    }

    fn issue(&mut self, report: &mut ScanReport, path: &Path, message: String) {
        let path = path.to_string_lossy();
        self.incomplete.insert(PathBuf::from(path.as_ref()));
        report.issues.push(ScanIssue {
            path: path.into_owned(),
            message: format!("partial scan: {message}"),
        });
    }
}

#[cfg(test)]
#[derive(Clone)]
pub(super) enum WalkFault {
    Directory(PathBuf),
    Entry(PathBuf),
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
    pub(super) coverage: &'a mut Coverage,
    #[cfg(test)]
    pub(super) fault: Option<&'a WalkFault>,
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
pub(crate) async fn walk_directory(params: &mut WalkDirectoryParams<'_>) -> Result<(), ScanError> {
    let mut visited: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    // Each stack entry carries its depth below the root (0 = the root itself);
    // the TV show/season shape is depth-relative.
    let mut stack: Vec<(PathBuf, usize)> = vec![(params.root.to_path_buf(), 0)];

    while let Some((dir, depth)) = stack.pop() {
        if params.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        // Only symlinks need a canonical path: lstat is far cheaper than realpath.
        let is_symlink = match tokio::fs::symlink_metadata(&dir).await {
            Ok(m) => m.file_type().is_symlink(),
            Err(e) if depth == 0 => {
                return Err(ScanError::FsError(format!(
                    "cannot inspect library root {}: {e}",
                    dir.display()
                )));
            }
            Err(e) => {
                params.coverage.issue(
                    params.report,
                    &dir,
                    format!("cannot inspect directory: {e}"),
                );
                continue;
            }
        };

        let loop_key = if is_symlink {
            match tokio::fs::canonicalize(&dir).await {
                Ok(c) => c,
                Err(e) if depth == 0 => {
                    return Err(ScanError::FsError(format!(
                        "cannot resolve library root {}: {e}",
                        dir.display()
                    )));
                }
                Err(e) => {
                    params.coverage.issue(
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

        if let Some((canonical, alias)) = visited.get_key_value(&loop_key) {
            // Directory order can change. A skipped alias is never evidence
            // that a previously indexed file under that spelling disappeared.
            let opened = alias.as_ref().unwrap_or(canonical);
            params.coverage.skipped_aliases.insert(
                PathBuf::from(dir.to_string_lossy().as_ref()),
                opened.to_owned(),
            );
            continue;
        }

        let opened = tokio::fs::read_dir(&dir).await;
        #[cfg(test)]
        let opened = match params.fault {
            Some(WalkFault::Directory(path)) if *path == dir => {
                Err(std::io::ErrorKind::PermissionDenied.into())
            }
            _ => opened,
        };
        let mut entries = match opened {
            Ok(entries) => entries,
            Err(e) if depth == 0 => {
                return Err(ScanError::FsError(format!(
                    "cannot read library root {}: {e}",
                    dir.display()
                )));
            }
            Err(e) => {
                params
                    .coverage
                    .issue(params.report, &dir, format!("cannot read directory: {}", e));
                continue;
            }
        };

        // An open failure at one alias must not suppress a readable sibling.
        visited.insert(loop_key, is_symlink.then(|| dir.to_owned()));
        let mut read_any = false;
        let mut entry_failed = false;
        loop {
            if params.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let next = entries.next_entry().await;
            #[cfg(test)]
            let next = match (&next, params.fault) {
                (Ok(Some(entry)), Some(WalkFault::Entry(path))) if entry.path() == *path => {
                    Err(std::io::Error::other("entry unavailable"))
                }
                _ => next,
            };
            let entry = match next {
                Ok(Some(e)) => {
                    read_any = true;
                    entry_failed = false;
                    e
                }
                Ok(None) => {
                    // Parents are fully processed before any children. Only
                    // retain exceptions to an already known coverage gap.
                    if !params.coverage.incomplete.is_empty() {
                        params
                            .coverage
                            .enumerated
                            .insert(PathBuf::from(dir.to_string_lossy().as_ref()));
                    }
                    break;
                }
                Err(e) => {
                    params.coverage.issue(
                        params.report,
                        &dir,
                        format!("error reading entry: {}", e),
                    );
                    // A broken directory stream may return the same error
                    // forever. Retry once to allow a single bad entry.
                    if entry_failed {
                        break;
                    }
                    entry_failed = true;
                    continue;
                }
            };

            handle_entry(&mut HandleEntryParams {
                entry,
                depth,
                stack: &mut stack,
                extensions: params.extensions,
                scanned_files: params.scanned_files,
                coverage: params.coverage,
                report: params.report,
                tv_layout: params.tv_layout,
                on_file_found: params.on_file_found.as_mut(),
            })
            .await;
        }
        if depth == 0 && !read_any && entry_failed {
            return Err(ScanError::FsError(format!(
                "could not enumerate library root {}",
                params.root.display()
            )));
        }
    }
    if params.coverage.is_partial() {
        params
            .scanned_files
            .retain(|file| !params.coverage.uncertain(&file.db_path));
    }
    Ok(())
}

/// Bundled parameters for [`handle_entry`].
struct HandleEntryParams<'a> {
    entry: tokio::fs::DirEntry,
    depth: usize,
    stack: &'a mut Vec<(PathBuf, usize)>,
    extensions: &'a [&'a str],
    scanned_files: &'a mut Vec<ScannedFile>,
    coverage: &'a mut Coverage,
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
            params.coverage.issue(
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
    let target_type = if file_type.is_symlink() {
        match tokio::fs::metadata(&path).await {
            Ok(metadata) => metadata.file_type(),
            Err(e) => {
                params
                    .coverage
                    .issue(params.report, &path, format!("cannot inspect symlink: {e}"));
                return;
            }
        }
    } else {
        file_type
    };

    if target_type.is_dir() {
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

    if !target_type.is_file() {
        return;
    }

    // Snapshot the readdir-cached metadata so handle_file avoids a second stat.
    let entry_metadata = params.entry.metadata().await.ok();

    handle_file(&mut HandleFileParams {
        path: &path,
        entry_metadata: entry_metadata.as_ref(),
        extensions: params.extensions,
        scanned_files: params.scanned_files,
        coverage: params.coverage,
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
    coverage: &'a mut Coverage,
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

    let metadata = match params.entry_metadata {
        // Clone: the result borrows the readdir buffer; `Metadata` is ~96 bytes.
        Some(m) => m.clone(),
        None => match tokio::fs::metadata(params.path).await {
            Ok(m) => m,
            Err(e) => {
                params.coverage.issue(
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
                params.coverage.issue(
                    params.report,
                    params.path,
                    format!("cannot convert modification time: {}", e),
                );
                return;
            }
        },
        Err(e) => {
            params.coverage.issue(
                params.report,
                params.path,
                format!("cannot read modification time: {}", e),
            );
            return;
        }
    };

    // Both the presence index and buffered file own the path.
    params.coverage.seen.insert(db_path.clone());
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
