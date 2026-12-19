use super::model::{Collection, CollectionItem, NewCollection, NewCollectionItem};
use crate::models::error::ModelError;
use crate::{CollectionId, CollectionItemId, ItemId, ShowId, UserId};

use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use std::collections::HashSet;
use tokio::sync::oneshot;

pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewCollection,
) -> Result<Collection, ModelError> {
    let id = CollectionId::new();

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::Collections,
            columns: vec!["id", "name", "owner_user_id", "created_at", "updated_at"],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.name()),
                SqlValue::text(new.owner_user_id().to_string()),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
            ],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    Ok(Collection {
        id,
        name: new.name().to_owned(),
        owner_user_id: new.owner_user_id(),
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

pub async fn find_by_id(pool: &SqlitePool, id: CollectionId) -> Result<Collection, ModelError> {
    sqlx::query_as!(
        Collection,
        "SELECT id AS \"id!: CollectionId\", \
                name AS \"name!: String\", \
                owner_user_id AS \"owner_user_id!: UserId\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM collections WHERE id = ?1",
        &id
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)?
    .ok_or_else(|| ModelError::CollectionNotFound(id.to_string()))
}

pub async fn find_by_owner_id(
    pool: &SqlitePool,
    owner_user_id: UserId,
) -> Result<Vec<Collection>, ModelError> {
    sqlx::query_as!(
        Collection,
        "SELECT id AS \"id!: CollectionId\", \
                name AS \"name!: String\", \
                owner_user_id AS \"owner_user_id!: UserId\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM collections WHERE owner_user_id = ?1 ORDER BY name",
        owner_user_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// Rename a collection; `CollectionNotFound` when the id does not exist.
pub async fn update_name(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: CollectionId,
    name: &str,
) -> Result<Collection, ModelError> {
    let now = crate::util::now_secs()?;

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::Collections,
            set_columns: vec!["name", "updated_at"],
            set_values: vec![SqlValue::text(name), SqlValue::integer(now)],
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    let rows = rx
        .await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    if rows == 0 {
        return Err(ModelError::CollectionNotFound(id.to_string()));
    }

    find_by_id(pool, id).await
}

/// Delete a collection; membership rows cascade via the FK. Idempotent.
pub async fn delete(write_actor: &WriteActorHandle, id: CollectionId) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::Collections,
            filter_columns: vec!["id"],
            filter_values: vec![SqlValue::text(id.to_string())],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn count_by_owner_id(
    pool: &SqlitePool,
    owner_user_id: UserId,
) -> Result<i64, ModelError> {
    let count = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM collections WHERE owner_user_id = ?1",
        owner_user_id
    )
    .fetch_one(pool)
    .await
    .map_err(ModelError::from)?;
    Ok(count)
}

/// Add a member; exactly one of `media_item_id` / `show_id` must be set (the
/// schema CHECK enforces it). A duplicate target surfaces the UNIQUE constraint
/// as `DatabaseError`.
pub async fn add_item(
    write_actor: &WriteActorHandle,
    new: &NewCollectionItem,
) -> Result<CollectionItem, ModelError> {
    let id = CollectionItemId::new();

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::CollectionItems,
            columns: vec![
                "id",
                "collection_id",
                "media_item_id",
                "show_id",
                "created_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.collection_id.to_string()),
                SqlValue::opt_text(new.media_item_id.as_ref().map(|v| v.to_string())),
                SqlValue::opt_text(new.show_id.as_ref().map(|v| v.to_string())),
                SqlValue::integer(new.created_at),
            ],
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;

    Ok(CollectionItem {
        id,
        collection_id: new.collection_id.clone(),
        media_item_id: new.media_item_id.clone(),
        show_id: new.show_id.clone(),
        created_at: new.created_at,
    })
}

/// Remove a media item from a collection. Idempotent.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn remove_item(
    write_actor: &WriteActorHandle,
    collection_id: CollectionId,
    media_item_id: ItemId,
) -> Result<(), ModelError> {
    remove_membership(write_actor, collection_id, Some(media_item_id), None)
        .await
        .map(|_| ())
}

/// Remove a TV show from a collection. Idempotent.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn remove_show(
    write_actor: &WriteActorHandle,
    collection_id: CollectionId,
    show_id: ShowId,
) -> Result<(), ModelError> {
    remove_membership(write_actor, collection_id, None, Some(show_id))
        .await
        .map(|_| ())
}

/// Remove a membership row; exactly one target id must be set, and the bool
/// reports whether a row was actually deleted.
pub async fn remove_membership(
    write_actor: &WriteActorHandle,
    collection_id: CollectionId,
    media_item_id: Option<ItemId>,
    show_id: Option<ShowId>,
) -> Result<bool, ModelError> {
    let (filter_columns, filter_values) = match (media_item_id, show_id) {
        (Some(media_item_id), None) => (
            vec!["collection_id", "media_item_id"],
            vec![
                SqlValue::text(collection_id.to_string()),
                SqlValue::text(media_item_id.to_string()),
            ],
        ),
        (None, Some(show_id)) => (
            vec!["collection_id", "show_id"],
            vec![
                SqlValue::text(collection_id.to_string()),
                SqlValue::text(show_id.to_string()),
            ],
        ),
        _ => {
            return Err(ModelError::InvalidModel(
                "membership must target exactly one of media item or show",
            ));
        }
    };

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::CollectionItems,
            filter_columns,
            filter_values,
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    let rows = rx
        .await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(rows > 0)
}

/// All memberships in a collection, oldest first.
#[cfg(any(test, feature = "test-utils"))]
pub async fn find_items_by_collection_id(
    pool: &SqlitePool,
    collection_id: CollectionId,
) -> Result<Vec<CollectionItem>, ModelError> {
    sqlx::query_as!(
        CollectionItem,
        "SELECT id AS \"id!: CollectionItemId\", \
                collection_id AS \"collection_id!: CollectionId\", \
                media_item_id AS \"media_item_id?: ItemId\", \
                show_id AS \"show_id?: ShowId\", \
                created_at AS \"created_at!: i64\" \
         FROM collection_items WHERE collection_id = ?1 ORDER BY created_at, id",
        collection_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// Whether the item is already a member. The service calls this so a duplicate
/// add is a no-op instead of a 500 from the UNIQUE constraint.
pub async fn is_item_in_collection(
    pool: &SqlitePool,
    collection_id: CollectionId,
    media_item_id: ItemId,
) -> Result<bool, ModelError> {
    // EXISTS stops at the first row — COUNT(*) scans the whole match set.
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM collection_items \
          WHERE collection_id = ?1 AND media_item_id = ?2) AS \"exists!: bool\"",
        collection_id,
        media_item_id
    )
    .fetch_one(pool)
    .await
    .map_err(ModelError::from)?;
    Ok(exists)
}

pub async fn is_show_in_collection(
    pool: &SqlitePool,
    collection_id: CollectionId,
    show_id: ShowId,
) -> Result<bool, ModelError> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM collection_items \
          WHERE collection_id = ?1 AND show_id = ?2) AS \"exists!: bool\"",
        collection_id,
        show_id
    )
    .fetch_one(pool)
    .await
    .map_err(ModelError::from)?;
    Ok(exists)
}

/// Whether the membership target (exactly one id set) is already in the
/// collection.
pub async fn is_member(
    pool: &SqlitePool,
    collection_id: CollectionId,
    media_item_id: Option<ItemId>,
    show_id: Option<ShowId>,
) -> Result<bool, ModelError> {
    match (media_item_id, show_id) {
        (Some(media_item_id), None) => {
            is_item_in_collection(pool, collection_id, media_item_id).await
        }
        (None, Some(show_id)) => is_show_in_collection(pool, collection_id, show_id).await,
        _ => Err(ModelError::InvalidModel(
            "membership must target exactly one of media item or show",
        )),
    }
}

/// The collections containing a target item or show — the picker's
/// already-in / not-in probe.
pub async fn find_collection_ids_containing(
    pool: &SqlitePool,
    media_item_id: Option<&ItemId>,
    show_id: Option<&ShowId>,
) -> Result<HashSet<CollectionId>, ModelError> {
    let rows = sqlx::query_scalar!(
        "SELECT collection_id AS \"collection_id!: CollectionId\" \
         FROM collection_items \
         WHERE media_item_id = ?1 OR show_id = ?2",
        media_item_id,
        show_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)?;
    Ok(rows.into_iter().collect())
}
