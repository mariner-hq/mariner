//! Retention: expiry, the global cache budget and orphan/temp-file sweeps.
//! The maintenance task and explicit deletion share the cleanup operations.

use super::*;
use crate::{DownloadId, JobId};
use mariner_db::models::download::{self};
use mariner_db::models::job as job_store;
use std::path::PathBuf;

/// Containers a prepared copy may use (mirrors `CODEC_CANDIDATES`).
const ARTIFACT_EXTENSIONS: &[&str] = &["mp4", "webm", "mkv"];

/// The only final-artifact shape this service writes. The sweep deletes by name,
/// so it must never touch anything else — a cache dir pointed at a data volume
/// would otherwise unlink the database and media files.
fn is_artifact_name(name: &str) -> bool {
    let mut parts = name.split('.');
    let (Some(stem), Some(ext), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    DownloadId::parse_str(stem).is_ok() && ARTIFACT_EXTENSIONS.contains(&ext)
}

/// `{download-id}.part.{ext}` — the only temp-file shape this service writes.
pub(crate) fn is_partial_name(name: &str) -> bool {
    let mut parts = name.split('.');
    let (Some(stem), Some(marker), Some(ext), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    marker == "part" && DownloadId::parse_str(stem).is_ok() && ARTIFACT_EXTENSIONS.contains(&ext)
}

impl DownloadService {
    /// Expired artifacts, crash orphans, stale temp files, unreferenced artifacts
    /// and the global cache budget.
    pub async fn cleanup_expired(&self) -> Result<usize, DownloadServiceError> {
        self.transfers.cleanup(&self.pool).await;
        let now = Self::now();
        let mut cleaned = 0;
        for row in download::find_expired(&self.pool, now).await? {
            // Never leave a worker encoding into a row that no longer exists.
            self.cancel_job(row.job_id.as_ref()).await;
            self.purge(&row).await;
            cleaned += 1;
        }
        // A crash between insert and enqueue leaves a row with no job. A crash
        // after enqueue is not an orphan: an active job means the worker adopts
        // the row on its first run.
        for row in download::find_orphans(&self.pool, now - 3_600).await? {
            let key = format!(
                "download:{}:{}:{}",
                row.user_id, row.media_item_id, row.rendition_hash
            );
            if let Some(job) = job_store::find_active_by_dedupe_key(&self.pool, &key).await? {
                tracing::debug!(job_id = %job.id, download_id = %row.id, "retention: keeping an unlinked row with an active job");
                continue;
            }
            self.purge(&row).await;
            cleaned += 1;
        }
        cleaned += self.sweep_partial_files(now - 3_600).await;
        cleaned += self.sweep_orphan_artifacts(now - 3_600).await;
        cleaned += self.evict_to_budget().await?;
        Ok(cleaned)
    }

    /// Cancel the queue job behind a row (best effort — the row is going away).
    pub(super) async fn cancel_job(&self, job_id: Option<&JobId>) {
        if let (Some(queue), Some(job_id)) = (self.queue.get(), job_id) {
            let _ = queue.cancel(job_id, None, true).await;
        }
    }

    /// The row can be removed mid-encode, leaving the renamed file unreferenced.
    async fn sweep_orphan_artifacts(&self, older_than: i64) -> usize {
        // Canonicalize inside the blocking task: it walks every path component
        // synchronously and must not block a runtime thread.
        let referenced_paths: Vec<String> = match download::all_file_paths(&self.pool).await {
            Ok(paths) => paths,
            Err(_) => return 0,
        };
        let dir = self.cache_dir.clone();
        tokio::task::spawn_blocking(move || {
            let referenced: std::collections::HashSet<PathBuf> = referenced_paths
                .iter()
                .filter_map(|path| std::fs::canonicalize(path).ok())
                .collect();
            let mut removed = 0;
            let Ok(entries) = std::fs::read_dir(&dir) else {
                return 0;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if !file_type.is_file() {
                    continue;
                }
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !is_artifact_name(&name) {
                    continue;
                }
                if std::fs::canonicalize(&path)
                    .ok()
                    .is_some_and(|canonical| referenced.contains(&canonical))
                {
                    continue;
                }
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                let modified = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs() as i64)
                    .unwrap_or(0);
                if modified < older_than && std::fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
            }
            removed
        })
        .await
        .unwrap_or(0)
    }

    /// LRU eviction to the global cache budget: oldest ready artifact first.
    async fn evict_to_budget(&self) -> Result<usize, DownloadServiceError> {
        if self.limits.max_cache_bytes == 0 {
            return Ok(0);
        }
        let budget = i64::try_from(self.limits.max_cache_bytes).unwrap_or(i64::MAX);
        let mut used = download::total_ready_bytes(&self.pool).await?;
        if used <= budget {
            return Ok(0);
        }
        let mut removed = 0;
        for row in download::find_ready_oldest(&self.pool).await? {
            if used <= budget {
                break;
            }
            let bytes = row.file_size.unwrap_or(row.estimated_bytes);
            self.purge(&row).await;
            used = used.saturating_sub(bytes);
            removed += 1;
        }
        Ok(removed)
    }

    /// Remove `{id}.part.{ext}` temp files older than `older_than`.
    async fn sweep_partial_files(&self, older_than: i64) -> usize {
        let dir = self.cache_dir.clone();
        tokio::task::spawn_blocking(move || {
            let mut removed = 0;
            let Ok(entries) = std::fs::read_dir(&dir) else {
                return 0;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !is_partial_name(&name) {
                    continue;
                }
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                let modified = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs() as i64)
                    .unwrap_or(0);
                if modified < older_than && std::fs::remove_file(entry.path()).is_ok() {
                    removed += 1;
                }
            }
            removed
        })
        .await
        .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweeps_only_touch_files_this_service_writes() {
        let id = DownloadId::new().to_string();
        assert!(is_artifact_name(&format!("{id}.mp4")));
        assert!(is_artifact_name(&format!("{id}.webm")));
        assert!(is_partial_name(&format!("{id}.part.mp4")));

        // A cache dir pointed somewhere else must never lose foreign files.
        assert!(!is_artifact_name("mariner.db"));
        assert!(!is_artifact_name("mariner.db-wal"));
        assert!(!is_artifact_name("poster.jpg"));
        assert!(!is_artifact_name("notes.mp4"));
        assert!(!is_artifact_name(&format!("{id}.mp4.bak")));
        assert!(!is_partial_name("archive.7z"));
        assert!(!is_partial_name(&format!("{id}.part.mp4.tmp")));
    }
}
