//! Favorite service — the user's watchlist (MAR-022, ADR-022/027).
//!
//! One business capability: the set of media items a user has marked as a
//! favorite. Add/remove are idempotent toggles; listing is paginated and
//! fully enriched (same batch path as every item-returning surface).

use crate::domain::ItemId;
use crate::models::favorite;
use crate::models::media_item;
use crate::parental::ContentRestriction;
use crate::services::browse::{default_owner_id, enrich_items, PaginatedItemsResult};
use crate::services::parental::assert_item_viewable;
use crate::services::ServiceError;
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashMap;

/// Watchlist capability: add/remove/list favorites for the default owner
/// (ADR-027). Replaced by the authenticated user at MAR-033/034.
#[derive(Clone)]
pub struct FavoriteService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl FavoriteService {
    /// Create a favorite service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    /// Attach the handle. Called from main.rs after AppState construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> &WriteActorHandle {
        self.write_actor
            .as_ref()
            .expect("write_actor not set — call with_write_actor() before any write")
    }

    /// List the owner's favorites, most recently added first, paginated and
    /// fully enriched.
    ///
    /// Pagination happens in SQL (`LIMIT/OFFSET` on the `list_for_user_paginated`
    /// query) rather than loading every favorite and slicing in memory.
    /// `restriction` (MAR-034) excludes restricted items at the query layer.
    pub async fn list(
        &self,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        let owner = default_owner_id(&self.pool, self.wa()).await?;
        let total = favorite::count_by_user_id(&self.pool, owner.clone(), restriction).await?;
        let page = favorite::list_for_user_paginated(&self.pool, owner, offset, limit, restriction)
            .await?;

        let item_ids: Vec<ItemId> = page.iter().map(|f| f.media_item_id.clone()).collect();

        // Batch-load the page's items, then reorder to favorite recency
        // (`find_by_ids` returns rows in no particular order).
        let items = media_item::find_by_ids(&self.pool, &item_ids).await?;
        let mut by_id: HashMap<ItemId, media_item::MediaItem> =
            items.into_iter().map(|i| (i.id.clone(), i)).collect();
        let ordered: Vec<media_item::MediaItem> = page
            .iter()
            .filter_map(|f| by_id.remove(&f.media_item_id))
            .collect();

        let items = enrich_items(&self.pool, self.wa(), ordered).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }

    /// Add a media item to the watchlist. Idempotent — a duplicate add
    /// returns the existing row unchanged (the toggle-button no-op).
    ///
    /// Returns `ModelError::MediaItemNotFound` for a nonexistent item. A
    /// `restriction` (MAR-034) also reports restricted items as not found so
    /// the toggle cannot be used to enumerate restricted items.
    pub async fn add(
        &self,
        media_item_id: ItemId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<(), ServiceError> {
        assert_item_viewable(&self.pool, restriction, media_item_id.clone()).await?;
        media_item::find_by_id(&self.pool, media_item_id.clone()).await?;
        let owner = default_owner_id(&self.pool, self.wa()).await?;
        favorite::add(&self.pool, self.wa(), owner, media_item_id.clone()).await?;
        tracing::info!(item_id = %media_item_id, "favorite added");
        Ok(())
    }

    /// Remove a media item from the watchlist. Idempotent — removing a
    /// never-favorited item succeeds.
    pub async fn remove(&self, media_item_id: ItemId) -> Result<(), ServiceError> {
        let owner = default_owner_id(&self.pool, self.wa()).await?;
        favorite::remove(self.wa(), owner, media_item_id.clone()).await?;
        tracing::info!(item_id = %media_item_id, "favorite removed");
        Ok(())
    }
}
