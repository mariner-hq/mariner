//! Item service — the delete path.
//!
//! One business capability: removing a media item from the library. The DB
//! rows go through the WriteActor's `DeleteItem` command (RESTRICT rows are
//! deleted in FK order); server-owned caches (downloads, subtitles, trickplay)
//! are collected for the caller to remove — media files on disk are never
//! touched.

use crate::domain::ItemId;
use crate::models::error::ModelError;
use crate::models::{download, media_item};
use crate::services::ServiceError;
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::path::PathBuf;

/// Result of a deletion: the server-owned cache paths the caller should
/// remove (in one `spawn_blocking` pass, ADR-016) after the DB commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemDeleteResult {
    pub cache_paths: Vec<PathBuf>,
}

/// Media item deletion — DB teardown plus cache-path collection.
#[derive(Debug, Clone)]
pub struct ItemService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    subtitles_cache_dir: PathBuf,
    trickplay_cache_dir: PathBuf,
}

impl ItemService {
    pub fn new(
        pool: SqlitePool,
        subtitles_cache_dir: PathBuf,
        trickplay_cache_dir: PathBuf,
    ) -> Self {
        Self {
            pool,
            write_actor: None,
            subtitles_cache_dir,
            trickplay_cache_dir,
        }
    }

    /// Attach the write actor. Called after construction in the binary crate.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Delete a media item and everything that references it.
    ///
    /// Returns the cache paths to clean up (download files, the per-item
    /// subtitle dir, the per-item trickplay dir). `MediaItemNotFound` when the
    /// item does not exist. A later rescan re-imports the file.
    pub async fn delete(&self, item_id: ItemId) -> Result<ItemDeleteResult, ServiceError> {
        // Existence check first — 404 for unknown ids, and the download rows
        // must be read before the cascade removes them.
        media_item::find_by_id(&self.pool, item_id.clone()).await?;
        let downloads = download::find_by_item_id(&self.pool, item_id.clone()).await?;

        let mut cache_paths: Vec<PathBuf> = downloads
            .iter()
            .map(|d| PathBuf::from(&d.file_path))
            .collect();
        cache_paths.push(self.subtitles_cache_dir.join(item_id.to_string()));
        cache_paths.push(self.trickplay_cache_dir.join(item_id.to_string()));

        self.wa()?
            .delete_item(item_id)
            .await
            .map_err(|e| ServiceError::Repository(ModelError::DatabaseError(e.to_string())))?;

        Ok(ItemDeleteResult { cache_paths })
    }
}
