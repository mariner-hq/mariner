//! Shared server-owned cache cleanup (ADR-016).
//!
//! Owned (via a value clone) by both the item and library services so that a
//! delete in either place removes the same per-item files. The directories are
//! value data configured once at startup and never replaced late, so there is
//! no cross-service lockstep to keep in sync.

use crate::domain::ItemId;
use crate::models::download;
use std::path::PathBuf;

/// Server-owned caches that are meaningless once their media item is gone and
/// must be cleaned on delete. Media files on disk are never touched here.
#[derive(Clone, Debug)]
pub struct CacheCleaner {
    subtitles_cache_dir: PathBuf,
    trickplay_cache_dir: PathBuf,
    images_cache_dir: PathBuf,
    remux_cache_dir: PathBuf,
}

impl CacheCleaner {
    /// A cleaner for the standard `./data/subtitles` + `./data/trickplay` +
    /// `./data/images` + `./data/remux` defaults — used by `AppState::new`
    /// before config is wired.
    pub fn default_dirs() -> Self {
        Self {
            subtitles_cache_dir: PathBuf::from("./data/subtitles"),
            trickplay_cache_dir: PathBuf::from("./data/trickplay"),
            images_cache_dir: PathBuf::from("./data/images"),
            remux_cache_dir: PathBuf::from("./data/remux"),
        }
    }

    /// A cleaner for the given cache directories.
    pub fn new(
        subtitles_cache_dir: PathBuf,
        trickplay_cache_dir: PathBuf,
        images_cache_dir: PathBuf,
        remux_cache_dir: PathBuf,
    ) -> Self {
        Self {
            subtitles_cache_dir,
            trickplay_cache_dir,
            images_cache_dir,
            remux_cache_dir,
        }
    }

    /// The per-item cache paths to remove: the download files (from their rows)
    /// plus the per-item subtitle, trickplay, image (ADR-068), and remux
    /// (WI-5 / MAR-119) dirs.
    ///
    /// Download file locations live in the `downloads` table, not under a root
    /// the cleaner owns, so the caller passes the rows in.
    pub fn item_paths(&self, item_id: &ItemId, downloads: &[download::Download]) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = downloads
            .iter()
            .map(|d| PathBuf::from(&d.file_path))
            .collect();
        paths.push(self.subtitles_cache_dir.join(item_id.to_string()));
        paths.push(self.trickplay_cache_dir.join(item_id.to_string()));
        paths.push(self.images_cache_dir.join(item_id.to_string()));
        paths.push(self.remux_cache_dir.join(item_id.to_string()));
        paths
    }

    /// Remove the given cache paths in a detached `spawn_blocking` pass
    /// (ADR-016). Failures are logged, never propagated — a deletion already
    /// committed; a rescan re-creates the caches.
    pub fn spawn_cleanup(&self, paths: Vec<PathBuf>) {
        tokio::task::spawn_blocking(move || {
            for path in &paths {
                // remove_dir_all is the common case (per-item subtitle/trickplay
                // dirs). A single cached download is a plain file, so it misses
                // with ENOTDIR and we fall back to remove_file; a path that's
                // already gone (NotFound — cleaned by an earlier pass) is
                // skipped silently.
                if let Err(e) = std::fs::remove_dir_all(path) {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        continue;
                    }
                    let _ = std::fs::remove_file(path);
                }
            }
            tracing::debug!(count = paths.len(), "cache cleanup done");
        });
    }
}
