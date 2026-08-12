//! Collection service — user-owned collections of media items (MAR-016,
//! ADR-022/027).
//!
//! One business capability: curated, ordered collections (playlists) plus
//! their item membership. All collections attach to the single default owner
//! until MAR-033/034 introduce real accounts — the same pattern as smart
//! playlists and playback state.

use crate::domain::{CollectionId, ItemId};
use crate::models::collection::{self, NewCollection, NewCollectionItem};
use crate::models::media_item;
use crate::models::Collection;
use crate::models::ModelError;
use crate::parental::ContentRestriction;
use crate::services::browse::{default_owner_id, enrich_items, PaginatedItemsResult};
use crate::services::parental::assert_item_viewable;
use crate::services::ServiceError;
use crate::util;
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashMap;

/// A collection paired with the number of items it contains.
#[derive(Debug, Clone)]
pub struct CollectionWithCount {
    /// The collection row.
    pub collection: Collection,
    /// Number of media items in the collection.
    pub item_count: i64,
}

/// Collection capability: CRUD for user-owned collections plus item
/// membership management (ADR-027).
#[derive(Clone)]
pub struct CollectionService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl CollectionService {
    /// Create a collection service backed by the given pool.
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

    /// List the owner's collections, ordered by name, each with its item count.
    pub async fn list(&self) -> Result<Vec<CollectionWithCount>, ServiceError> {
        let owner = default_owner_id(&self.pool, self.wa()).await?;
        let collections = collection::find_by_owner_id(&self.pool, owner).await?;
        let ids: Vec<CollectionId> = collections.iter().map(|c| c.id.clone()).collect();
        let counts = collection::count_items_by_collection_ids(&self.pool, &ids).await?;

        Ok(collections
            .into_iter()
            .map(|collection| CollectionWithCount {
                item_count: counts.get(&collection.id).copied().unwrap_or(0),
                collection,
            })
            .collect())
    }

    /// Fetch a single collection with its item count.
    ///
    /// Returns `ModelError::CollectionNotFound` for a nonexistent id.
    pub async fn get(&self, id: CollectionId) -> Result<CollectionWithCount, ServiceError> {
        let collection = collection::find_by_id(&self.pool, id.clone()).await?;
        let item_count = collection::count_items_by_collection_id(&self.pool, id, None).await?;
        Ok(CollectionWithCount {
            collection,
            item_count,
        })
    }

    /// Create a collection for the default owner.
    ///
    /// An empty (or whitespace-only) name is rejected with
    /// `ModelError::InvalidModel` (422) before any write.
    pub async fn create(&self, name: &str) -> Result<Collection, ServiceError> {
        let owner = default_owner_id(&self.pool, self.wa()).await?;
        let now = util::now_secs()?;

        let new = NewCollection::builder()
            .owner_user_id(owner)
            .name(name.to_owned())
            .created_at(now)
            .updated_at(now)
            .build()?;

        let collection = collection::insert(self.wa(), &new).await?;
        tracing::info!(
            collection_id = %collection.id,
            name = %collection.name,
            "collection created"
        );
        Ok(collection)
    }

    /// Rename a collection, returning the updated row with its item count.
    ///
    /// An empty (or whitespace-only) name is rejected with
    /// `ModelError::InvalidModel` (422) before any write; the repository's
    /// `update_name` reports a missing collection as a 404.
    pub async fn update_name(
        &self,
        id: CollectionId,
        name: &str,
    ) -> Result<CollectionWithCount, ServiceError> {
        if name.trim().is_empty() {
            return Err(ModelError::InvalidModel("name must not be empty").into());
        }
        let collection = collection::update_name(&self.pool, self.wa(), id.clone(), name).await?;
        tracing::info!(
            collection_id = %id,
            name = %collection.name,
            "collection renamed"
        );
        let item_count = collection::count_items_by_collection_id(&self.pool, id, None).await?;
        Ok(CollectionWithCount {
            collection,
            item_count,
        })
    }

    /// Delete a collection. Idempotent — deleting a nonexistent collection
    /// succeeds (membership rows cascade away with the parent).
    pub async fn delete(&self, id: CollectionId) -> Result<(), ServiceError> {
        collection::delete(self.wa(), id.clone()).await?;
        tracing::info!(collection_id = %id, "collection deleted");
        Ok(())
    }

    /// List a collection's items, paginated and fully enriched, in
    /// position order.
    ///
    /// Returns `ModelError::CollectionNotFound` for a nonexistent collection.
    /// `restriction` (MAR-034) excludes restricted items at the query layer.
    pub async fn list_items(
        &self,
        id: CollectionId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PaginatedItemsResult, ServiceError> {
        collection::find_by_id(&self.pool, id.clone()).await?;
        let total =
            collection::count_items_by_collection_id(&self.pool, id.clone(), restriction).await?;
        let rows = collection::find_items_by_collection_id_paginated(
            &self.pool,
            id,
            offset,
            limit,
            restriction,
        )
        .await?;

        // Batch-load the page's items, then reorder to the membership
        // (position) order — `find_by_ids` returns rows in no particular order.
        let item_ids: Vec<ItemId> = rows.iter().map(|r| r.media_item_id.clone()).collect();
        let items = media_item::find_by_ids(&self.pool, &item_ids).await?;
        let mut by_id: HashMap<ItemId, media_item::MediaItem> =
            items.into_iter().map(|i| (i.id.clone(), i)).collect();
        let ordered: Vec<media_item::MediaItem> = rows
            .iter()
            .filter_map(|r| by_id.remove(&r.media_item_id))
            .collect();

        let items = enrich_items(&self.pool, self.wa(), ordered).await?;
        Ok(PaginatedItemsResult {
            items,
            total,
            offset,
            limit,
        })
    }

    /// Add a media item to a collection.
    ///
    /// A duplicate (already-member) add is a no-op success — the collection
    /// toggle-button UX, same reasoning as MAR-022's idempotent favorite add.
    /// A missing collection or media item yields a 404. When `position` is
    /// `None` the item is appended at the end of the collection. A
    /// `restriction` (MAR-034) also reports restricted items as not found so
    /// membership endpoints cannot be used to enumerate restricted items.
    pub async fn add_item(
        &self,
        id: CollectionId,
        media_item_id: ItemId,
        position: Option<i64>,
        restriction: Option<&ContentRestriction>,
    ) -> Result<(), ServiceError> {
        collection::find_by_id(&self.pool, id.clone()).await?;
        assert_item_viewable(&self.pool, restriction, media_item_id.clone()).await?;
        media_item::find_by_id(&self.pool, media_item_id.clone()).await?;

        if collection::is_item_in_collection(&self.pool, id.clone(), media_item_id.clone()).await? {
            tracing::debug!(
                collection_id = %id,
                item_id = %media_item_id,
                "item already in collection — no-op"
            );
            return Ok(());
        }

        let position = match position {
            Some(p) if p >= 0 => p,
            Some(_) => {
                return Err(ModelError::InvalidModel("position must be non-negative").into());
            }
            None => collection::count_items_by_collection_id(&self.pool, id.clone(), None).await?,
        };
        let now = util::now_secs()?;

        collection::add_item(
            self.wa(),
            &NewCollectionItem {
                collection_id: id.clone(),
                media_item_id: media_item_id.clone(),
                position,
                created_at: now,
            },
        )
        .await?;
        tracing::info!(
            collection_id = %id,
            item_id = %media_item_id,
            position = position,
            "item added to collection"
        );
        Ok(())
    }

    /// Remove a media item from a collection. Idempotent.
    pub async fn remove_item(
        &self,
        id: CollectionId,
        media_item_id: ItemId,
    ) -> Result<(), ServiceError> {
        collection::find_by_id(&self.pool, id.clone()).await?;
        collection::remove_item(self.wa(), id.clone(), media_item_id.clone()).await?;
        tracing::info!(
            collection_id = %id,
            item_id = %media_item_id,
            "item removed from collection"
        );
        Ok(())
    }

    /// Reorder a collection's items by replacing each item's position.
    ///
    /// The ordering slice is `(media_item_id, new_position)` pairs. The
    /// repository applies them in a single transaction; positions must be
    /// non-negative. A missing collection yields a 404.
    pub async fn reorder(
        &self,
        id: CollectionId,
        ordering: &[(ItemId, i64)],
    ) -> Result<(), ServiceError> {
        collection::find_by_id(&self.pool, id.clone()).await?;
        if ordering.iter().any(|(_, position)| *position < 0) {
            return Err(ModelError::InvalidModel("positions must be non-negative").into());
        }
        collection::reorder_items(self.wa(), id.clone(), ordering).await?;
        tracing::info!(
            collection_id = %id,
            items = ordering.len(),
            "collection reordered"
        );
        Ok(())
    }
}
