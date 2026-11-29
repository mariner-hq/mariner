//! Filesystem sweeps for startup reconciliation.
//!
//! Every function here is a bound-checked, path-contained pass over one cache
//! root. Deletion is deliberately narrow: only direct `UUID` children of a
//! canonical root (HLS sessions, remux item dirs) and app-minted file shapes
//! are candidates; symlinks are never followed and the root itself is never a
//! candidate.

use super::{HlsSweep, RemuxSweep, StartupReport, TempShape, TempSweep};
use crate::services::media::download::is_partial_name;
use crate::services::RemuxService;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// HLS sweep
// ---------------------------------------------------------------------------

pub(super) struct HlsScan {
    /// Canonicalised cache root; `None` when the directory does not exist.
    root: Option<PathBuf>,
    /// App-minted session directories (direct `UUID`-named children).
    pub(super) dirs: Vec<PathBuf>,
}

pub(super) async fn scan_hls(
    spec: &HlsSweep,
    max_entries: usize,
    report: &mut StartupReport,
) -> HlsScan {
    let root = match tokio::fs::canonicalize(&spec.root).await {
        Ok(root) => root,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return HlsScan {
                root: None,
                dirs: Vec::new(),
            };
        }
        Err(error) => {
            report.record_error(&format!("hls cache {}", spec.root.display()), &error);
            return HlsScan {
                root: None,
                dirs: Vec::new(),
            };
        }
    };
    let mut entries = match tokio::fs::read_dir(&root).await {
        Ok(entries) => entries,
        Err(error) => {
            report.record_error(&format!("hls cache {}", root.display()), &error);
            return HlsScan {
                root: Some(root),
                dirs: Vec::new(),
            };
        }
    };
    let mut dirs = Vec::new();
    loop {
        if report.hls.scanned as usize >= max_entries {
            report.truncated = true;
            break;
        }
        let entry = match entries.next_entry().await {
            Ok(Some(entry)) => entry,
            Ok(None) => break,
            Err(error) => {
                report.record_error("hls cache entry", &error);
                break;
            }
        };
        report.hls.scanned += 1;
        // `file_type` does not follow symlinks: a symlinked entry is foreign
        // and is never descended into or removed.
        let file_type = match entry.file_type().await {
            Ok(file_type) => file_type,
            Err(error) => {
                report.record_error(&format!("hls entry {}", entry.path().display()), &error);
                continue;
            }
        };
        if !file_type.is_dir() {
            report.hls.foreign_entries_skipped += 1;
            continue;
        }
        if !is_app_id(&entry.file_name()) || entry.path().parent() != Some(root.as_path()) {
            report.hls.foreign_entries_skipped += 1;
            continue;
        }
        dirs.push(entry.path());
    }
    HlsScan {
        root: Some(root),
        dirs,
    }
}

pub(super) async fn sweep_hls(
    spec: &HlsSweep,
    scan: HlsScan,
    protected: &std::collections::HashSet<PathBuf>,
    report: &mut StartupReport,
) {
    let Some(root) = scan.root else {
        return;
    };
    let cutoff = SystemTime::now()
        .checked_sub(spec.grace)
        .unwrap_or(UNIX_EPOCH);
    for dir in scan.dirs {
        // Defensive re-check: the root was canonicalised, the name is a UUID,
        // and the parent check ran at scan time. A path that no longer sits
        // directly under the root is never removed.
        if dir.parent() != Some(root.as_path()) || !dir.file_name().is_some_and(is_app_id) {
            report.hls.foreign_entries_skipped += 1;
            continue;
        }
        if protected.contains(&dir) {
            report.hls.live_dirs_kept += 1;
            continue;
        }
        let fresh = match tokio::fs::symlink_metadata(&dir).await {
            Ok(metadata) => match metadata.modified() {
                Ok(modified) => modified > cutoff,
                // Unknown mtime: never treat it as stale.
                Err(_) => true,
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                report.record_error(&format!("hls session dir {}", dir.display()), &error);
                continue;
            }
        };
        if fresh {
            report.hls.live_dirs_kept += 1;
            continue;
        }
        match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => report.hls.session_dirs_removed += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                report.record_error(&format!("remove hls session dir {}", dir.display()), &error);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Remux sweep
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RemuxKind {
    /// `.mp4` without a `.done` or `.failed` marker — an interrupted job.
    Partial,
    /// `.mp4` with a `.done` marker — a completed cache entry.
    Completed,
    /// `.mp4` with a `.failed` tombstone.
    Tombstoned,
}

pub(super) struct RemuxItemScan {
    dir: PathBuf,
    /// `.mp4` files inside the item dir.
    pub(super) files: Vec<PathBuf>,
}

pub(super) struct RemuxScan {
    root: Option<PathBuf>,
    pub(super) items: Vec<RemuxItemScan>,
}

pub(super) async fn scan_remux(
    spec: &RemuxSweep,
    max_entries: usize,
    report: &mut StartupReport,
) -> RemuxScan {
    let root = match tokio::fs::canonicalize(&spec.root).await {
        Ok(root) => root,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return RemuxScan {
                root: None,
                items: Vec::new(),
            };
        }
        Err(error) => {
            report.record_error(&format!("remux cache {}", spec.root.display()), &error);
            return RemuxScan {
                root: None,
                items: Vec::new(),
            };
        }
    };
    let mut entries = match tokio::fs::read_dir(&root).await {
        Ok(entries) => entries,
        Err(error) => {
            report.record_error(&format!("remux cache {}", root.display()), &error);
            return RemuxScan {
                root: Some(root),
                items: Vec::new(),
            };
        }
    };
    let mut items = Vec::new();
    let mut scanned = 0_usize;
    loop {
        if scanned >= max_entries {
            report.truncated = true;
            break;
        }
        let entry = match entries.next_entry().await {
            Ok(Some(entry)) => entry,
            Ok(None) => break,
            Err(error) => {
                report.record_error("remux cache entry", &error);
                break;
            }
        };
        scanned += 1;
        let file_type = match entry.file_type().await {
            Ok(file_type) => file_type,
            Err(error) => {
                report.record_error(&format!("remux entry {}", entry.path().display()), &error);
                continue;
            }
        };
        if !file_type.is_dir()
            || !is_app_id(&entry.file_name())
            || entry.path().parent() != Some(root.as_path())
        {
            report.remux.foreign_entries_skipped += 1;
            continue;
        }
        let mut files = Vec::new();
        let mut inner = match tokio::fs::read_dir(entry.path()).await {
            Ok(inner) => inner,
            Err(error) => {
                report.record_error(
                    &format!("remux item dir {}", entry.path().display()),
                    &error,
                );
                continue;
            }
        };
        loop {
            if scanned >= max_entries {
                report.truncated = true;
                break;
            }
            let file = match inner.next_entry().await {
                Ok(Some(file)) => file,
                Ok(None) => break,
                Err(error) => {
                    report.record_error(&format!("remux item {}", entry.path().display()), &error);
                    break;
                }
            };
            scanned += 1;
            // Only regular files are candidates; symlinks and directories are
            // foreign and never removed (remove_file does not follow links).
            let Ok(file_type) = file.file_type().await else {
                continue;
            };
            if !file_type.is_file() || !file.path().to_string_lossy().ends_with(".mp4") {
                continue;
            }
            files.push(file.path());
        }
        items.push(RemuxItemScan {
            dir: entry.path(),
            files,
        });
    }
    RemuxScan {
        root: Some(root),
        items,
    }
}

async fn remux_kind(path: &Path) -> RemuxKind {
    if tokio::fs::try_exists(RemuxService::done_marker_for(path))
        .await
        .unwrap_or(false)
    {
        RemuxKind::Completed
    } else if tokio::fs::try_exists(RemuxService::failed_marker_for(path))
        .await
        .unwrap_or(false)
    {
        RemuxKind::Tombstoned
    } else {
        RemuxKind::Partial
    }
}

pub(super) async fn sweep_remux(
    spec: &RemuxSweep,
    scan: RemuxScan,
    protected: &std::collections::HashSet<PathBuf>,
    report: &mut StartupReport,
) {
    let Some(root) = scan.root else {
        return;
    };
    let now = SystemTime::now();
    let ttl_cutoff = now.checked_sub(spec.ttl).unwrap_or(UNIX_EPOCH);
    let retry_cutoff = now.checked_sub(spec.retry_after).unwrap_or(UNIX_EPOCH);
    let partial_cutoff = now.checked_sub(spec.partial_grace).unwrap_or(UNIX_EPOCH);

    for item in scan.items {
        if item.dir.parent() != Some(root.as_path()) || !item.dir.file_name().is_some_and(is_app_id)
        {
            report.remux.foreign_entries_skipped += 1;
            continue;
        }
        let mut removed_any = false;
        for file in &item.files {
            if protected.contains(file) {
                report.remux.live_files_kept += 1;
                continue;
            }
            let kind = remux_kind(file).await;
            let modified = match tokio::fs::metadata(file).await {
                Ok(metadata) => metadata.modified().ok(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    report.record_error(&format!("remux file {}", file.display()), &error);
                    continue;
                }
            };
            match kind {
                RemuxKind::Completed => {
                    if modified.is_some_and(|modified| modified <= ttl_cutoff) {
                        match tokio::fs::remove_file(file).await {
                            Ok(()) => {
                                report.remux.completed_removed += 1;
                                removed_any = true;
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(error) => {
                                report.record_error(
                                    &format!("remove remux file {}", file.display()),
                                    &error,
                                );
                                continue;
                            }
                        }
                        remove_marker(&RemuxService::done_marker_for(file), report).await;
                    } else {
                        report.remux.live_files_kept += 1;
                    }
                }
                RemuxKind::Tombstoned => {
                    let marker = RemuxService::failed_marker_for(file);
                    let marker_modified = tokio::fs::metadata(&marker)
                        .await
                        .ok()
                        .and_then(|metadata| metadata.modified().ok());
                    if marker_modified.is_some_and(|modified| modified <= retry_cutoff) {
                        // A failed attempt's partial is unusable; clear both
                        // so the next request retries from scratch.
                        match tokio::fs::remove_file(file).await {
                            Ok(()) => {
                                report.remux.tombstones_removed += 1;
                                removed_any = true;
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(error) => {
                                report.record_error(
                                    &format!("remove failed remux partial {}", file.display()),
                                    &error,
                                );
                                continue;
                            }
                        }
                        remove_marker(&marker, report).await;
                    } else {
                        report.remux.live_files_kept += 1;
                    }
                }
                RemuxKind::Partial => {
                    if modified.is_some_and(|modified| modified <= partial_cutoff) {
                        match tokio::fs::remove_file(file).await {
                            Ok(()) => {
                                report.remux.partials_removed += 1;
                                removed_any = true;
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(error) => {
                                report.record_error(
                                    &format!("remove remux partial {}", file.display()),
                                    &error,
                                );
                            }
                        }
                    } else {
                        report.remux.live_files_kept += 1;
                    }
                }
            }
        }

        if sweep_orphan_markers(&item.dir, &retry_cutoff, &ttl_cutoff, report).await {
            removed_any = true;
        }

        // `remove_dir` (not `remove_dir_all`): a directory with any survivor
        // — including a foreign file this sweep must not touch — stays.
        if removed_any {
            match tokio::fs::remove_dir(&item.dir).await {
                Ok(()) => report.remux.empty_item_dirs_removed += 1,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
                    ) => {}
                Err(error) => {
                    report.record_error(
                        &format!("remove remux item dir {}", item.dir.display()),
                        &error,
                    );
                }
            }
        }
    }
}

/// Remove `.done` / `.failed` markers whose target `.mp4` is already gone,
/// once they are past their policy window. Returns whether anything went.
async fn sweep_orphan_markers(
    item_dir: &Path,
    retry_cutoff: &SystemTime,
    ttl_cutoff: &SystemTime,
    report: &mut StartupReport,
) -> bool {
    let Ok(mut entries) = tokio::fs::read_dir(item_dir).await else {
        return false;
    };
    let mut removed = false;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let Ok(file_type) = entry.file_type().await else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let (cutoff, target) = if let Some(base) = name.strip_suffix(".done") {
            (*ttl_cutoff, item_dir.join(base))
        } else if let Some(base) = name.strip_suffix(".failed") {
            (*retry_cutoff, item_dir.join(base))
        } else {
            continue;
        };
        // Only an orphan marker (target already gone) is swept here; markers
        // beside a live target follow that target's own policy above.
        if tokio::fs::try_exists(&target).await.unwrap_or(true) {
            continue;
        }
        let stale = entry
            .metadata()
            .await
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .is_some_and(|modified| modified <= cutoff);
        if !stale {
            continue;
        }
        match tokio::fs::remove_file(entry.path()).await {
            Ok(()) => {
                report.remux.orphan_markers_removed += 1;
                removed = true;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                report.record_error(
                    &format!("remove orphan marker {}", entry.path().display()),
                    &error,
                );
            }
        }
    }
    removed
}

async fn remove_marker(marker: &Path, report: &mut StartupReport) {
    match tokio::fs::remove_file(marker).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            report.record_error(&format!("remove remux marker {}", marker.display()), &error);
        }
    }
}

// ---------------------------------------------------------------------------
// App temporary files
// ---------------------------------------------------------------------------

pub(super) async fn sweep_temp(spec: &TempSweep, max_entries: usize, report: &mut StartupReport) {
    let root = match tokio::fs::canonicalize(&spec.root).await {
        Ok(root) => root,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            report.record_error(&format!("temp cache {}", spec.root.display()), &error);
            return;
        }
    };
    let cutoff = SystemTime::now()
        .checked_sub(spec.grace)
        .unwrap_or(UNIX_EPOCH);
    let depth = match spec.shape {
        TempShape::DownloadPart => 1,
        TempShape::ImageTmp => 3,
    };
    let mut budget = max_entries;
    sweep_temp_dir(&root, spec.shape, depth, &cutoff, &mut budget, report).await;
    if budget == 0 {
        report.truncated = true;
    }
}

/// Walk at most `depth` levels under `dir`, removing only app-minted temp
/// files. The recursion itself is bounded by `budget`.
async fn sweep_temp_dir(
    dir: &Path,
    shape: TempShape,
    depth: usize,
    cutoff: &SystemTime,
    budget: &mut usize,
    report: &mut StartupReport,
) {
    if depth == 0 || *budget == 0 {
        return;
    }
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(_) => return,
    };
    while *budget > 0 {
        let entry = match entries.next_entry().await {
            Ok(Some(entry)) => entry,
            _ => break,
        };
        *budget = budget.saturating_sub(1);
        report.temp.scanned += 1;
        // Symlinks are never followed or removed: `symlink_metadata` keeps a
        // link to a user file out of the sweep.
        let Ok(metadata) = tokio::fs::symlink_metadata(entry.path()).await else {
            continue;
        };
        if metadata.is_dir() {
            if matches!(shape, TempShape::ImageTmp) {
                Box::pin(sweep_temp_dir(
                    &entry.path(),
                    shape,
                    depth - 1,
                    cutoff,
                    budget,
                    report,
                ))
                .await;
            }
            continue;
        }
        if !metadata.is_file() || !is_temp_name(&entry.file_name(), shape) {
            continue;
        }
        let stale = metadata
            .modified()
            .is_ok_and(|modified| modified <= *cutoff);
        if !stale {
            report.temp.live_files_kept += 1;
            continue;
        }
        match tokio::fs::remove_file(entry.path()).await {
            Ok(()) => report.temp.files_removed += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                report.record_error(
                    &format!("remove temp file {}", entry.path().display()),
                    &error,
                );
            }
        }
    }
}

/// `{image-id}.tmp{pid}` — the image proxy's write-then-rename temp shape.
fn is_image_tmp(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    let Some((_, suffix)) = name.rsplit_once(".tmp") else {
        return false;
    };
    !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_temp_name(name: &OsStr, shape: TempShape) -> bool {
    match shape {
        TempShape::DownloadPart => name.to_str().is_some_and(is_partial_name),
        TempShape::ImageTmp => is_image_tmp(name),
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Whether an entry name is an identifier this app mints (`UUID`): session
/// dirs are UUID v4, remux item dirs are UUID v7 `ItemId`s. Anything else is
/// foreign and never removed.
fn is_app_id(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| Uuid::parse_str(name).is_ok())
}
