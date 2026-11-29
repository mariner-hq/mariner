//! Favorite service — the user's watchlist.
//!
//! One business capability: the set of media items a user has marked as a
//! favorite. Add/remove are idempotent toggles; listing is paginated and
//! fully enriched (same batch path as every item-returning surface).

use crate::services::access::assert_item_visible;
use crate::services::browse::{enrich_items, PaginatedItemsResult};
use crate::services::{ServiceError, Viewer};
use crate::{ItemId, UserId};
use mariner_db::models::favorite;
use mariner_db::models::media_item;
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashMap;

/// Watchlist capability: add/remove/list a user's favorites.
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

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// List a viewer's favorites, most recently added first, paginated and
    /// fully enriched.
    ///
    /// Pagination happens in SQL (`LIMIT/OFFSET` on the `list_for_user_paginated`
    /// query) rather than loading every favorite and slicing in memory. The
    /// viewer's parental ceiling **and** library grants filter at the query
    /// layer, so this list can never disagree with `/browse/favorites`: a
    /// favorite whose library was revoked disappears from both.
    pub async fn list(
        &self,
        viewer: &Viewer,
        offset: i64,
        limit: i64,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        let user_id =
            viewer
                .user_id
                .clone()
                .ok_or(mariner_db::models::ModelError::InvalidModel(
                    "favorites require an authenticated viewer",
                ))?;
        let total = favorite::count_by_user_id(
            &self.pool,
            user_id.clone(),
            viewer.restriction(),
            viewer.allowed_libraries(),
        )
        .await?;
        let page = favorite::list_for_user_paginated(
            &self.pool,
            user_id.clone(),
            offset,
            limit,
            viewer.restriction(),
            viewer.allowed_libraries(),
        )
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

        let items = enrich_items(&self.pool, ordered, Some(user_id)).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
            next_cursor: None,
        })
    }

    /// Whether a viewer has this item on their watchlist.
    ///
    /// The toggle responses (the Jellyfin-compatible played/favorite endpoints)
    /// need the opposite flag without loading the whole watchlist.
    pub async fn is_favorited(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
    ) -> Result<bool, ServiceError> {
        Ok(favorite::is_favorited(&self.pool, user_id, media_item_id).await?)
    }

    /// Add a media item to the watchlist. Idempotent — a duplicate add
    /// returns the existing row unchanged (the toggle-button no-op).
    ///
    /// The item must be visible to the viewer (present, granted, and within the
    /// parental ceiling) or it is reported as not found — the same 404 rule as
    /// the item detail, so the toggle cannot be used to enumerate items the
    /// viewer may not open.
    pub async fn add(&self, viewer: &Viewer, media_item_id: ItemId) -> Result<(), ServiceError> {
        let user_id =
            viewer
                .user_id
                .clone()
                .ok_or(mariner_db::models::ModelError::InvalidModel(
                    "favorites require an authenticated viewer",
                ))?;
        assert_item_visible(&self.pool, viewer, media_item_id.clone()).await?;
        favorite::add(&self.pool, self.wa()?, user_id, media_item_id.clone()).await?;
        tracing::info!(item_id = %media_item_id, "favorite added");
        Ok(())
    }

    /// Remove a media item from the watchlist. Idempotent — removing a
    /// never-favorited item succeeds.
    pub async fn remove(&self, user_id: UserId, media_item_id: ItemId) -> Result<(), ServiceError> {
        favorite::remove(self.wa()?, user_id, media_item_id.clone()).await?;
        tracing::info!(item_id = %media_item_id, "favorite removed");
        Ok(())
    }
}
