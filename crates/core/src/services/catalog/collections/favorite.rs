//! Favorite service — the user's watchlist: idempotent toggles, enriched listing.

use crate::services::access::assert_item_visible;
use crate::services::browse::{PaginatedItemsResult, enrich_item_summaries};
use crate::services::{ServiceError, Viewer};
use crate::{ItemId, UserId};
use mariner_db::models::favorite;
use mariner_db::models::media_item;
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashMap;

#[derive(Clone)]
pub struct FavoriteService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl FavoriteService {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// List a viewer's favorites, most recently added first, paginated and enriched.
    ///
    /// Pagination happens in SQL; the parental ceiling and library grants filter at the
    /// query layer, so a favorite whose library was revoked disappears here too.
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

        // Batch-load the page's items, then reorder to favorite recency.
        let items = media_item::find_by_ids(&self.pool, &item_ids).await?;
        let mut by_id: HashMap<ItemId, media_item::MediaItem> =
            items.into_iter().map(|i| (i.id.clone(), i)).collect();
        let ordered: Vec<media_item::MediaItem> = page
            .iter()
            .filter_map(|f| by_id.remove(&f.media_item_id))
            .collect();

        let items = enrich_item_summaries(&self.pool, ordered, Some(user_id)).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
            next_cursor: None,
        })
    }

    /// Add a media item to the watchlist; a duplicate add returns the existing row.
    ///
    /// An invisible item (absent, ungranted, over the parental ceiling) is reported as
    /// not found, so the toggle cannot enumerate items the viewer may not open.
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

    /// Remove a media item from the watchlist; removing a never-favorited item succeeds.
    pub async fn remove(&self, user_id: UserId, media_item_id: ItemId) -> Result<(), ServiceError> {
        favorite::remove(self.wa()?, user_id, media_item_id.clone()).await?;
        tracing::info!(item_id = %media_item_id, "favorite removed");
        Ok(())
    }
}
