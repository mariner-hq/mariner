//! Filesystem inspection primitives for admin/health surfaces.
//!
//! Both functions are **blocking** by design — API handlers must call them
//! inside `spawn_blocking`. They never follow symlinks: `dir_size`
//! walks the real directory tree only, and `disk_usage` reads the mounted
//! filesystem containing `path`.

use std::io;
use std::path::Path;

/// Disk usage of the filesystem containing `path` (via `statvfs`).
///
/// Returns `None` when the path does not exist or `statvfs` fails (e.g. a
/// non-unix platform, or a path on an unmounted location).
pub fn disk_usage(path: &Path) -> Option<DiskUsage> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: `libc::statvfs` is plain-old-data; an all-zero value is a
        // valid initial value for the out-parameter.
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: statvfs only reads the path; `c_path` is a valid
        // NUL-terminated buffer for the duration of the call, and `stat` is a
        // valid writable out-parameter.
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
        if rc != 0 {
            return None;
        }
        let block_size = stat.f_frsize.max(1) as u64;
        let total = stat.f_blocks as u64 * block_size;
        let free = stat.f_bavail as u64 * block_size;
        Some(DiskUsage {
            total_bytes: total,
            free_bytes: free,
            used_bytes: total.saturating_sub(free),
        })
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Recursively sum the size of every regular file under `path` (bytes).
///
/// Follows no symlinks and ignores directories it cannot read (permission
/// errors on a subtree are skipped, not fatal). The root itself may be a file.
pub fn dir_size(path: &Path) -> io::Result<u64> {
    let mut total = 0u64;
    if path.is_file() {
        return Ok(path.metadata()?.len());
    }
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue, // unreadable subtree — count what we can
        };
        for entry in entries.flatten() {
            let entry_path = entry.path();
            let file_type = match entry.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            if file_type.is_dir() {
                stack.push(entry_path);
            } else if file_type.is_file() {
                total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
            }
        }
    }
    Ok(total)
}

/// Snapshot of a mounted filesystem's capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskUsage {
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
}

pub mod external;
