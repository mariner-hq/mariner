use super::model::{Collection, CollectionItem, NewCollection, NewCollectionItem};
use crate::models::error::ModelError;
use crate::{CollectionId, CollectionItemId, ItemId, ShowId, UserId};

use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::SqlitePool;
use std::collections::HashSet;
use tokio::sync::oneshot;

/// Insert a new collection and return the full row with its generated id.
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(Collection {
        id,
        name: new.name().to_owned(),
        owner_user_id: new.owner_user_id(),
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

/// Find a collection by its id.
pub async fn find_by_id(pool: &SqlitePool, id: CollectionId) -> Result<Collection, ModelError> {
    sqlx::query_as::<_, Collection>(
        "SELECT id, name, owner_user_id, created_at, updated_at FROM collections WHERE id = ?1",
    )
    .bind(id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::CollectionNotFound(id.to_string()))
}

/// Find all collections owned by a given user, ordered by name.
pub async fn find_by_owner_id(
    pool: &SqlitePool,
    owner_user_id: UserId,
) -> Result<Vec<Collection>, ModelError> {
    sqlx::query_as::<_, Collection>(
        "SELECT id, name, owner_user_id, created_at, updated_at \
         FROM collections WHERE owner_user_id = ?1 ORDER BY name",
    )
    .bind(owner_user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Update a collection's name, returning the updated row.
///
/// Returns `CollectionNotFound` if no collection with the given id exists.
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::CollectionNotFound(id.to_string()));
    }

    find_by_id(pool, id).await
}

/// Delete a collection by its id.
///
/// Succeeds even if the collection does not exist (idempotent).
/// Collection membership rows are removed via `ON DELETE CASCADE`.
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Return the number of collections owned by a given user.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn count_by_owner_id(
    pool: &SqlitePool,
    owner_user_id: UserId,
) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM collections WHERE owner_user_id = ?1")
        .bind(owner_user_id)
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Add a media item or TV show to a collection.
///
/// Exactly one of `new.media_item_id` / `new.show_id` must be set (the
/// schema CHECK enforces it). Returns `DatabaseError` if the target is already
/// in the collection (UNIQUE on `collection_id, media_item_id` /
/// `collection_id, show_id`).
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(CollectionItem {
        id,
        collection_id: new.collection_id.clone(),
        media_item_id: new.media_item_id.clone(),
        show_id: new.show_id.clone(),
        created_at: new.created_at,
    })
}

/// Remove a media item from a collection by its id.
///
/// Idempotent — returns `Ok()` even if the row does not exist.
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

/// Remove a TV show from a collection by its id. Idempotent.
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

/// Remove a membership row (media item or show). Exactly one of the target
/// ids must be set; idempotent. Returns whether a row was actually deleted.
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows > 0)
}

/// Find all memberships in a collection, oldest first.
#[cfg(any(test, feature = "test-utils"))]
pub async fn find_items_by_collection_id(
    pool: &SqlitePool,
    collection_id: CollectionId,
) -> Result<Vec<CollectionItem>, ModelError> {
    sqlx::query_as::<_, CollectionItem>(
        "SELECT id, collection_id, media_item_id, show_id, created_at \
         FROM collection_items WHERE collection_id = ?1 ORDER BY created_at, id",
    )
    .bind(collection_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Whether a media item is already a member of a collection.
///
/// One indexed lookup (the `UNIQUE(collection_id, media_item_id)` implicit
/// index). The service uses this to make duplicate adds a no-op instead of
/// surfacing the repo's UNIQUE-constraint `DatabaseError` as a 500.
pub async fn is_item_in_collection(
    pool: &SqlitePool,
    collection_id: CollectionId,
    media_item_id: ItemId,
) -> Result<bool, ModelError> {
    // EXISTS stops at the first row — COUNT(*) scans the whole match set.
    let row: (bool,) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM collection_items \
          WHERE collection_id = ?1 AND media_item_id = ?2)",
    )
    .bind(collection_id)
    .bind(media_item_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Whether a TV show is already a member of a collection.
pub async fn is_show_in_collection(
    pool: &SqlitePool,
    collection_id: CollectionId,
    show_id: ShowId,
) -> Result<bool, ModelError> {
    let row: (bool,) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM collection_items \
          WHERE collection_id = ?1 AND show_id = ?2)",
    )
    .bind(collection_id)
    .bind(show_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Whether a membership target (media item or show) is already in a
/// collection. Exactly one of the target ids must be set.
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

/// The collections that contain a membership target (item or show) — the
/// picker's "already in / not in" probe. One query, both columns.
pub async fn find_collection_ids_containing(
    pool: &SqlitePool,
    media_item_id: Option<&ItemId>,
    show_id: Option<&ShowId>,
) -> Result<HashSet<CollectionId>, ModelError> {
    let rows: Vec<(CollectionId,)> = sqlx::query_as(
        "SELECT collection_id FROM collection_items \
         WHERE media_item_id = ?1 OR show_id = ?2",
    )
    .bind(media_item_id)
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}
