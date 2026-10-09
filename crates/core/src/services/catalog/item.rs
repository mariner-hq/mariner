//! Item service — the delete path.
//!
//! One business capability: removing a media item from the library. The DB
//! rows go through the WriteActor's `DeleteItem` command (RESTRICT rows are
//! deleted in FK order); server-owned caches (downloads, subtitles, trickplay)
//! are collected and removed by a DETACHED background task. Media files on disk
//! are never touched. The background cleanup never shapes the public method
//! signatures (`Result<, ServiceError>`) — it runs fire-and-forget after the
//! DB commit so a slow/unavailable filesystem can't block the delete request.

use crate::services::{CacheCleaner, ServiceError};
use crate::ItemId;
use mariner_db::models::error::ModelError;
use mariner_db::models::{download, media_item};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::path::PathBuf;

/// A media-item deletion service.
#[derive(Clone)]
pub struct ItemService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    cache_cleaner: CacheCleaner,
}

impl ItemService {
    pub fn new(
        pool: SqlitePool,
        subtitles_cache_dir: PathBuf,
        trickplay_cache_dir: PathBuf,
        images_cache_dir: PathBuf,
        remux_cache_dir: PathBuf,
    ) -> Self {
        Self {
            pool,
            write_actor: None,
            cache_cleaner: CacheCleaner::new(
                subtitles_cache_dir,
                trickplay_cache_dir,
                images_cache_dir,
                remux_cache_dir,
            ),
        }
    }

    /// Attach the write actor. Called after construction in the binary crate.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Replace the cache dirs this service cleans. Configured once at startup;
    /// there is no pointer shared with another service to keep in sync.
    pub fn with_cache_cleaner(mut self, cleaner: CacheCleaner) -> Self {
        self.cache_cleaner = cleaner;
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Delete a media item and everything that references it.
    ///
    /// The DB teardown is synchronous; the server-owned cache files (download
    /// files, the per-item subtitle dir, the per-item trickplay dir) are
    /// removed by a background task. `MediaItemNotFound` when the item does not
    /// exist. A later rescan re-imports the file.
    pub async fn delete(&self, item_id: ItemId) -> Result<(), ServiceError> {
        // Existence check first — 404 for unknown ids, and the download rows
        // must be read before the cascade removes them.
        media_item::find_by_id(&self.pool, item_id.clone()).await?;
        let downloads = download::find_by_item_id(&self.pool, item_id.clone()).await?;
        let cache_paths = self.cache_cleaner.item_paths(&item_id, &downloads);

        self.wa()?
            .delete_item(item_id)
            .await
            .map_err(|e| ServiceError::Repository(ModelError::DatabaseError(e.to_string())))?;

        self.cache_cleaner.spawn_cleanup(cache_paths);
        Ok(())
    }

    /// Validate that every item exists and collect its server-owned cache paths
    /// (download files + per-item subtitle/trickplay/image/remux dirs). Must be
    /// called before deletion — the download rows are read here. Both reads are
    /// batched (no per-item round trip).
    pub async fn collect_cache_paths(
        &self,
        item_ids: &[ItemId],
    ) -> Result<Vec<std::path::PathBuf>, ServiceError> {
        if item_ids.is_empty() {
            return Ok(Vec::new());
        }

        let items = media_item::find_by_ids(&self.pool, item_ids).await?;
        let found: std::collections::HashSet<ItemId> =
            items.into_iter().map(|item| item.id).collect();
        for item_id in item_ids {
            if !found.contains(item_id) {
                // Produce the canonical `MediaItemNotFound` error for the caller.
                media_item::find_by_id(&self.pool, item_id.clone()).await?;
            }
        }

        let downloads = download::find_by_item_ids(&self.pool, item_ids).await?;
        let mut by_item: std::collections::HashMap<ItemId, Vec<mariner_db::models::Download>> =
            std::collections::HashMap::new();
        for download in downloads {
            by_item
                .entry(download.media_item_id.clone())
                .or_default()
                .push(download);
        }

        let mut cache_paths = Vec::new();
        for item_id in item_ids {
            let downloads = by_item.remove(item_id).unwrap_or_default();
            cache_paths.extend(self.cache_cleaner.item_paths(item_id, &downloads));
        }
        Ok(cache_paths)
    }

    /// Spawn the detached cache cleanup collected by [`Self::collect_cache_paths`].
    pub fn cleanup_caches(&self, cache_paths: Vec<std::path::PathBuf>) {
        self.cache_cleaner.spawn_cleanup(cache_paths);
    }
}
