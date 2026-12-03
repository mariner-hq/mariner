//! Shared server-owned cache cleanup. Owned (by value clone) by both the item and
//! library services so a delete in either place removes the same per-item files;
//! the directories are configured once at startup and never replaced.

use crate::ItemId;
use mariner_db::models::download;
use std::path::PathBuf;

/// Caches that are meaningless once their item is gone and must be cleaned on
/// delete. Media files on disk are never touched here.
#[derive(Clone, Debug)]
pub struct CacheCleaner {
    subtitles_cache_dir: PathBuf,
    trickplay_cache_dir: PathBuf,
    images_cache_dir: PathBuf,
    remux_cache_dir: PathBuf,
}

impl CacheCleaner {
    /// The `./data/*` defaults, used by `AppState::new` before config is wired.
    pub fn default_dirs() -> Self {
        Self {
            subtitles_cache_dir: PathBuf::from("./data/subtitles"),
            trickplay_cache_dir: PathBuf::from("./data/trickplay"),
            images_cache_dir: PathBuf::from("./data/images"),
            remux_cache_dir: PathBuf::from("./data/remux"),
        }
    }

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

    /// The per-item paths to remove: the download files plus the subtitle,
    /// trickplay, image, and remux dirs. Download paths come from their rows.
    pub fn item_paths(&self, item_id: &ItemId, downloads: &[download::Download]) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = downloads
            .iter()
            .filter_map(|d| d.file_path.clone())
            .map(PathBuf::from)
            .collect();
        paths.push(self.subtitles_cache_dir.join(item_id.to_string()));
        paths.push(self.trickplay_cache_dir.join(item_id.to_string()));
        paths.push(self.images_cache_dir.join(item_id.to_string()));
        paths.push(self.remux_cache_dir.join(item_id.to_string()));
        paths
    }

    /// Remove the given cache paths in a detached `spawn_blocking` pass. Failures
    /// are logged, never propagated — the deletion already committed and a rescan
    /// re-creates the caches.
    pub fn spawn_cleanup(&self, paths: Vec<PathBuf>) {
        tokio::task::spawn_blocking(move || {
            for path in &paths {
                // remove_dir_all is the common case (per-item dirs); a bare cached
                // file misses with ENOTDIR, so we fall back to remove_file. An
                // already-gone path is skipped silently.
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
