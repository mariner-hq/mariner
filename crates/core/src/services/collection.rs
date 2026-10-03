//! Collection service — user-owned collections of media items.
//!
//! One business capability: curated collections plus their membership. A
//! collection is private to its owner (admins may manage any); every by-id
//! entry point answers a foreign id with the same 404 as a missing one.

use crate::services::browse::{BrowseService, PaginatedLibraryResult};
use crate::services::{ServiceError, Viewer};
use crate::util;
use crate::{CollectionId, ItemId, ShowId, UserId};
use mariner_db::models::browse_query::{BrowseQuery, BrowseScope};
use mariner_db::models::collection::{self, NewCollection, NewCollectionItem};
use mariner_db::models::Collection;
use mariner_db::models::ModelError;
use mariner_db::write_actor::WriteActorHandle;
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
    browse: BrowseService,
    write_actor: Option<WriteActorHandle>,
}

impl CollectionService {
    /// Create a collection service backed by the given pool. The caller
    /// replaces `browse` with the shared engine via [`Self::with_browse`].
    pub fn new(pool: SqlitePool) -> Self {
        let browse = BrowseService::new(pool.clone());
        Self {
            pool,
            browse,
            write_actor: None,
        }
    }

    /// Attach the application's shared browse engine.
    pub fn with_browse(mut self, browse: BrowseService) -> Self {
        self.browse = browse;
        self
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
        viewer: &Viewer,
        contains: Option<CollectionMembershipTarget>,
    ) -> Result<Vec<CollectionWithCount>, ServiceError> {
        let user_id = viewer.user_id.clone().ok_or(ModelError::InvalidModel(
            "collections require an authenticated viewer",
        ))?;
        let collections = collection::find_by_owner_id(&self.pool, user_id).await?;

        // Each card's count is the engine's count for that collection's scope:
        // the same predicate (and the same gating) as the page it opens.
        let mut with_counts = Vec::with_capacity(collections.len());
        for collection in collections {
            let count = self
                .browse
                .count_entries(
                    &BrowseQuery::new(BrowseScope::Collection(collection.id.clone()), 0, 1),
                    viewer,
                )
                .await?;
            with_counts.push((collection, count));
        }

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

        Ok(with_counts
            .into_iter()
            .map(|(collection, item_count)| CollectionWithCount {
                contains_target: probing.then(|| containing.contains(&collection.id)),
                item_count,
                collection,
            })
            .collect())
    }

    /// Fetch a single collection with its member count, enforcing ownership
    /// (admins may read any).
    ///
    /// Returns `ModelError::CollectionNotFound` for a nonexistent id and for a
    /// collection owned by somebody else — the two are indistinguishable, so an
    /// id alone can never be used to enumerate other users' collections.
    pub async fn get(
        &self,
        id: CollectionId,
        viewer: &Viewer,
    ) -> Result<CollectionWithCount, ServiceError> {
        let collection = owned_collection(&self.pool, id.clone(), viewer).await?;
        let item_count = self
            .browse
            .count_entries(&BrowseQuery::new(BrowseScope::Collection(id), 0, 1), viewer)
            .await?;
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

    /// Rename a collection, returning the updated row with its item count,
    /// enforcing ownership (admins may rename any).
    ///
    /// An empty (or whitespace-only) name is rejected with
    /// `ModelError::InvalidModel` (422) before any write; a missing or
    /// foreign collection is a 404.
    pub async fn update_name(
        &self,
        id: CollectionId,
        name: &str,
        viewer: &Viewer,
    ) -> Result<CollectionWithCount, ServiceError> {
        if name.trim().is_empty() {
            return Err(ModelError::InvalidModel("name must not be empty").into());
        }
        owned_collection(&self.pool, id.clone(), viewer).await?;
        let collection = collection::update_name(&self.pool, self.wa()?, id.clone(), name).await?;
        tracing::info!(
            collection_id = %id,
            name = %collection.name,
            "collection renamed"
        );
        let item_count = self
            .browse
            .count_entries(&BrowseQuery::new(BrowseScope::Collection(id), 0, 1), viewer)
            .await?;
        Ok(CollectionWithCount {
            collection,
            item_count,
            contains_target: None,
        })
    }

    /// Delete a collection, enforcing ownership (admins may delete any).
    /// A missing or foreign collection is a 404 — never a silent no-op, which
    /// would leak whether the id exists.
    pub async fn delete(&self, id: CollectionId, viewer: &Viewer) -> Result<(), ServiceError> {
        owned_collection(&self.pool, id.clone(), viewer).await?;
        collection::delete(self.wa()?, id.clone()).await?;
        tracing::info!(collection_id = %id, "collection deleted");
        Ok(())
    }

    /// List a collection's members as structured library entries, paginated
    /// and fully enriched — a TV member never surfaces as its episodes (they
    /// travel inside the show entry), matching search/genre/person.
    ///
    /// A missing or foreign collection is a 404. `viewer` also scopes the
    /// entries (grants + restriction) at the query layer.
    pub async fn list_items(
        &self,
        id: CollectionId,
        offset: i64,
        limit: i64,
        viewer: &Viewer,
    ) -> Result<PaginatedLibraryResult, ServiceError> {
        owned_collection(&self.pool, id.clone(), viewer).await?;
        self.browse
            .query_entries(
                &BrowseQuery::new(BrowseScope::Collection(id), offset, limit),
                viewer,
            )
            .await
    }

    /// Add a media item or TV show to a collection.
    ///
    /// Exactly one of `media_item_id` / `show_id` must be set. A duplicate
    /// (already-member) add is a no-op success — the collection toggle-button
    /// UX, same reasoning as the idempotent favorite add. A missing or foreign
    /// collection, a missing target, an ungranted library, and a target above
    /// the parental ceiling all yield a 404 (ADR-061: no existence leak).
    /// Membership carries no ordering: the page is ordered by the caller's
    /// sort tokens (ADR-070).
    pub async fn add_item(
        &self,
        id: CollectionId,
        media_item_id: Option<ItemId>,
        show_id: Option<ShowId>,
        viewer: &Viewer,
    ) -> Result<(), ServiceError> {
        owned_collection(&self.pool, id.clone(), viewer).await?;
        match (&media_item_id, &show_id) {
            (Some(media_item_id), None) => {
                crate::services::access::assert_item_visible(
                    &self.pool,
                    viewer,
                    media_item_id.clone(),
                )
                .await?;
            }
            (None, Some(show_id)) => {
                crate::services::access::assert_show_visible(&self.pool, viewer, show_id.clone())
                    .await?;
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

        let now = util::now_secs()?;

        collection::add_item(
            self.wa()?,
            &NewCollectionItem {
                collection_id: id.clone(),
                media_item_id: media_item_id.clone(),
                show_id: show_id.clone(),
                created_at: now,
            },
        )
        .await?;
        tracing::info!(
            collection_id = %id,
            ?media_item_id,
            ?show_id,
            "target added to collection"
        );
        Ok(())
    }

    /// Remove a membership (media item or show) from a collection, enforcing
    /// ownership (admins may manage any). Idempotent for an existing member
    /// slot: removing a target that is not a member succeeds. When both ids
    /// are given (the route's `{itemId}` slot serves either kind), the item
    /// membership is tried first, then the show membership.
    pub async fn remove_membership(
        &self,
        id: CollectionId,
        media_item_id: Option<ItemId>,
        show_id: Option<ShowId>,
        viewer: &Viewer,
    ) -> Result<(), ServiceError> {
        owned_collection(&self.pool, id.clone(), viewer).await?;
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
}

/// Ownership guard: a collection is private to its owner (admins may manage
/// any). A missing collection and a foreign one are the same 404, so an id
/// alone can never be used to probe another account's collections.
async fn owned_collection(
    pool: &SqlitePool,
    id: CollectionId,
    viewer: &Viewer,
) -> Result<Collection, ServiceError> {
    let collection = collection::find_by_id(pool, id.clone()).await?;
    let Some(user_id) = viewer.user_id.as_ref() else {
        return Err(ModelError::CollectionNotFound(collection.id.to_string()).into());
    };
    if viewer.is_admin || collection.owner_user_id == *user_id {
        return Ok(collection);
    }
    Err(ModelError::CollectionNotFound(collection.id.to_string()).into())
}
