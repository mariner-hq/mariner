//! Collection service — user-owned collections of media items.
//!
//! One business capability: curated, ordered collections (playlists) plus
//! their item membership. All collections attach to the single default owner
//! (the same pattern as smart playlists and playback state) until real
//! accounts land.

use crate::domain::{CollectionId, ItemId, ShowId, UserId};
use crate::models::collection::{self, NewCollection, NewCollectionItem};
use crate::models::Collection;
use crate::models::ModelError;
use crate::parental::ContentRestriction;
use crate::services::browse::{hydrate_matches, MixedItemsResult, PaginatedItemsResult};
use crate::services::parental::{assert_item_viewable, assert_show_viewable};
use crate::services::ServiceError;
use crate::util;
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashSet;

/// A collection paired with the number of members it contains (items + shows,
/// episodes collapsed) and, optionally, whether a given membership target is
/// in it (the picker probe).
#[derive(Debug, Clone)]
pub struct CollectionWithCount {
    /// The collection row.
    pub collection: Collection,
    /// Number of members (items + whole shows) in the collection.
    pub item_count: i64,
    /// Whether the `contains` target from [`CollectionService::list`] is a
    /// member — `None` when no target was probed.
    pub contains_target: Option<bool>,
}

/// The membership target probed by [`CollectionService::list`] — the
/// "which collections contain this item/show" picker query.
#[derive(Debug, Clone)]
pub enum CollectionMembershipTarget {
    Item(ItemId),
    Show(ShowId),
}

/// Collection capability: CRUD for user-owned collections plus item
/// membership management.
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

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// List a user's collections, ordered by name, each with its member
    /// count. When `contains` is given, each result also reports whether that
    /// item/show is a member — one batch query, no N+1.
    pub async fn list(
        &self,
        user_id: UserId,
        contains: Option<CollectionMembershipTarget>,
    ) -> Result<Vec<CollectionWithCount>, ServiceError> {
        let collections = collection::find_by_owner_id(&self.pool, user_id).await?;
        let ids: Vec<CollectionId> = collections.iter().map(|c| c.id.clone()).collect();
        let counts = collection::count_items_by_collection_ids(&self.pool, &ids).await?;

        let probing = contains.is_some();
        let containing = match contains {
            Some(CollectionMembershipTarget::Item(item_id)) => {
                collection::find_collection_ids_containing(&self.pool, Some(&item_id), None).await?
            }
            Some(CollectionMembershipTarget::Show(show_id)) => {
                collection::find_collection_ids_containing(&self.pool, None, Some(&show_id)).await?
            }
            None => HashSet::new(),
        };

        Ok(collections
            .into_iter()
            .map(|collection| CollectionWithCount {
                item_count: counts.get(&collection.id).copied().unwrap_or(0),
                contains_target: probing.then(|| containing.contains(&collection.id)),
                collection,
            })
            .collect())
    }

    /// Fetch a single collection with its member count.
    ///
    /// Returns `ModelError::CollectionNotFound` for a nonexistent id.
    pub async fn get(&self, id: CollectionId) -> Result<CollectionWithCount, ServiceError> {
        let collection = collection::find_by_id(&self.pool, id.clone()).await?;
        let item_count = collection::count_items_by_collection_id(&self.pool, id, None).await?;
        Ok(CollectionWithCount {
            collection,
            item_count,
            contains_target: None,
        })
    }

    /// Create a collection for the authenticated user.
    ///
    /// An empty (or whitespace-only) name is rejected with
    /// `ModelError::InvalidModel` (422) before any write.
    pub async fn create(&self, user_id: UserId, name: &str) -> Result<Collection, ServiceError> {
        let now = util::now_secs()?;

        let new = NewCollection::builder()
            .owner_user_id(user_id)
            .name(name.to_owned())
            .created_at(now)
            .updated_at(now)
            .build()?;

        let collection = collection::insert(self.wa()?, &new).await?;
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
        let collection = collection::update_name(&self.pool, self.wa()?, id.clone(), name).await?;
        tracing::info!(
            collection_id = %id,
            name = %collection.name,
            "collection renamed"
        );
        let item_count = collection::count_items_by_collection_id(&self.pool, id, None).await?;
        Ok(CollectionWithCount {
            collection,
            item_count,
            contains_target: None,
        })
    }

    /// Delete a collection. Idempotent — deleting a nonexistent collection
    /// succeeds (membership rows cascade away with the parent).
    pub async fn delete(&self, id: CollectionId) -> Result<(), ServiceError> {
        collection::delete(self.wa()?, id.clone()).await?;
        tracing::info!(collection_id = %id, "collection deleted");
        Ok(())
    }

    /// List a collection's members as a mixed items+shows union, paginated and
    /// fully enriched, in membership-position order — episodes never surface
    /// (they collapse into their show), matching search/genre/person.
    ///
    /// Returns `ModelError::CollectionNotFound` for a nonexistent collection.
    /// `restriction` excludes restricted rows at the query layer.
    pub async fn list_items(
        &self,
        id: CollectionId,
        offset: i64,
        limit: i64,
        restriction: Option<&ContentRestriction>,
        viewer: Option<UserId>,
    ) -> Result<MixedItemsResult, ServiceError> {
        collection::find_by_id(&self.pool, id.clone()).await?;
        let (items_total, shows_total, matches) = tokio::try_join!(
            collection::count_item_members_by_collection_id(&self.pool, id.clone(), restriction),
            collection::count_shows_by_collection_id(&self.pool, id.clone(), restriction),
            collection::find_mixed_by_collection_id_paginated(
                &self.pool,
                id,
                offset,
                limit,
                restriction,
            ),
        )?;
        let (items, shows) = hydrate_matches(&self.pool, matches, viewer).await?;

        Ok(MixedItemsResult {
            items: PaginatedItemsResult {
                items,
                total: items_total,
                offset,
                limit,
            },
            shows,
            shows_total,
        })
    }

    /// Add a media item or TV show to a collection.
    ///
    /// Exactly one of `media_item_id` / `show_id` must be set. A duplicate
    /// (already-member) add is a no-op success — the collection toggle-button
    /// UX, same reasoning as the idempotent favorite add. A missing collection,
    /// media item, or show yields a 404. When `position` is `None` the member
    /// is appended at the end of the collection. A `restriction` also reports
    /// restricted targets as not found so membership endpoints cannot be used
    /// to enumerate restricted content.
    pub async fn add_item(
        &self,
        id: CollectionId,
        media_item_id: Option<ItemId>,
        show_id: Option<ShowId>,
        position: Option<i64>,
        restriction: Option<&ContentRestriction>,
    ) -> Result<(), ServiceError> {
        collection::find_by_id(&self.pool, id.clone()).await?;
        match (&media_item_id, &show_id) {
            (Some(media_item_id), None) => {
                assert_item_viewable(&self.pool, restriction, media_item_id.clone()).await?;
                crate::models::media_item::find_by_id(&self.pool, media_item_id.clone()).await?;
            }
            (None, Some(show_id)) => {
                assert_show_viewable(&self.pool, restriction, show_id.clone()).await?;
                crate::models::tv_show::find_by_id(&self.pool, show_id.clone()).await?;
            }
            _ => {
                return Err(ModelError::InvalidModel(
                    "exactly one of media_item_id or show_id is required",
                )
                .into())
            }
        }

        if collection::is_member(
            &self.pool,
            id.clone(),
            media_item_id.clone(),
            show_id.clone(),
        )
        .await?
        {
            tracing::debug!(
                collection_id = %id,
                ?media_item_id,
                ?show_id,
                "target already in collection — no-op"
            );
            return Ok(());
        }

        let position = match position {
            Some(p) if p >= 0 => p,
            Some(_) => {
                return Err(ModelError::InvalidModel("position must be non-negative").into());
            }
            None => collection::next_position(&self.pool, id.clone()).await?,
        };
        let now = util::now_secs()?;

        collection::add_item(
            self.wa()?,
            &NewCollectionItem {
                collection_id: id.clone(),
                media_item_id: media_item_id.clone(),
                show_id: show_id.clone(),
                position,
                created_at: now,
            },
        )
        .await?;
        tracing::info!(
            collection_id = %id,
            ?media_item_id,
            ?show_id,
            position = position,
            "target added to collection"
        );
        Ok(())
    }

    /// Remove a membership (media item or show) from a collection. Idempotent.
    /// When both ids are given (the route's `{itemId}` slot serves either
    /// kind), the item membership is tried first, then the show membership.
    pub async fn remove_membership(
        &self,
        id: CollectionId,
        media_item_id: Option<ItemId>,
        show_id: Option<ShowId>,
    ) -> Result<(), ServiceError> {
        collection::find_by_id(&self.pool, id.clone()).await?;
        match (media_item_id, show_id) {
            (Some(media_item_id), None) => {
                collection::remove_membership(self.wa()?, id.clone(), Some(media_item_id), None)
                    .await?;
            }
            (None, Some(show_id)) => {
                collection::remove_membership(self.wa()?, id.clone(), None, Some(show_id)).await?;
            }
            (Some(media_item_id), Some(show_id)) => {
                collection::remove_membership(self.wa()?, id.clone(), Some(media_item_id), None)
                    .await?;
                collection::remove_membership(self.wa()?, id.clone(), None, Some(show_id)).await?;
            }
            _ => {
                return Err(ModelError::InvalidModel(
                    "membership must target exactly one of media item or show",
                )
                .into())
            }
        }
        tracing::info!(collection_id = %id, "membership removed from collection");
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
        collection::reorder_items(self.wa()?, id.clone(), ordering).await?;
        tracing::info!(
            collection_id = %id,
            items = ordering.len(),
            "collection reordered"
        );
        Ok(())
    }
}
