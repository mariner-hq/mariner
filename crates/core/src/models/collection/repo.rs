use super::model::{Collection, CollectionItem, NewCollection, NewCollectionItem};
use crate::domain::{CollectionId, CollectionItemId, ItemId, UserId};
use crate::models::error::ModelError;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::parental::ContentRestriction;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use tokio::sync::oneshot;

// ---------------------------------------------------------------------------
// Collection repository functions
// ---------------------------------------------------------------------------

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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Return the number of collections owned by a given user.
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

// ---------------------------------------------------------------------------
// CollectionItem repository functions
// ---------------------------------------------------------------------------

/// Add a media item to a collection at the given position.
///
/// Returns `DatabaseError` if the item is already in the collection
/// (UNIQUE constraint on `collection_id, media_item_id`).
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
                "position",
                "created_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.collection_id.to_string()),
                SqlValue::text(new.media_item_id.to_string()),
                SqlValue::integer(new.position),
                SqlValue::integer(new.created_at),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(CollectionItem {
        id,
        collection_id: new.collection_id.clone(),
        media_item_id: new.media_item_id.clone(),
        position: new.position,
        created_at: new.created_at,
    })
}

/// Remove a media item from a collection by its id.
///
/// Idempotent — returns `Ok(())` even if the row does not exist.
pub async fn remove_item(
    write_actor: &WriteActorHandle,
    collection_id: CollectionId,
    media_item_id: ItemId,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::CollectionItems,
            filter_columns: vec!["collection_id", "media_item_id"],
            filter_values: vec![
                SqlValue::text(collection_id.to_string()),
                SqlValue::text(media_item_id.to_string()),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Parameters for updating an item's position in a collection.
#[derive(Debug, Clone)]
pub struct UpdateItemPosition {
    pub collection_id: CollectionId,
    pub media_item_id: ItemId,
    pub position: i64,
}

/// Update the position of a media item within a collection.
///
/// Returns `Ok(())` even if the row does not exist (idempotent).
pub async fn update_item_position(
    write_actor: &WriteActorHandle,
    params: &UpdateItemPosition,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericUpdate {
            table: TableName::CollectionItems,
            set_columns: vec!["position"],
            set_values: vec![SqlValue::integer(params.position)],
            filter_columns: vec!["collection_id", "media_item_id"],
            filter_values: vec![
                SqlValue::text(params.collection_id.to_string()),
                SqlValue::text(params.media_item_id.to_string()),
            ],
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Find all items in a collection, ordered by position.
pub async fn find_items_by_collection_id(
    pool: &SqlitePool,
    collection_id: CollectionId,
) -> Result<Vec<CollectionItem>, ModelError> {
    sqlx::query_as::<_, CollectionItem>(
        "SELECT id, collection_id, media_item_id, position, created_at \
         FROM collection_items WHERE collection_id = ?1 ORDER BY position",
    )
    .bind(collection_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find items in a collection with offset/limit pagination, ordered by
/// position — the collection-browsing variant of
/// [`find_items_by_collection_id`] (MAR-016). `restriction` (MAR-034)
/// optionally excludes restricted items at the query layer.
pub async fn find_items_by_collection_id_paginated(
    pool: &SqlitePool,
    collection_id: CollectionId,
    offset: i64,
    limit: i64,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<CollectionItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT ci.id, ci.collection_id, ci.media_item_id, ci.position, ci.created_at \
         FROM collection_items ci",
    );
    push_content_rating_join(&mut builder, restriction, "ci.media_item_id");
    builder.push(" WHERE ci.collection_id = ");
    builder.push_bind(collection_id);
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY ci.position LIMIT ");
    builder.push_bind(limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);

    builder
        .build_query_as::<CollectionItem>()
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
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM collection_items \
         WHERE collection_id = ?1 AND media_item_id = ?2",
    )
    .bind(collection_id)
    .bind(media_item_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0 > 0)
}

/// Count the number of items in a collection.
/// `restriction` (MAR-034) optionally excludes restricted items.
pub async fn count_items_by_collection_id(
    pool: &SqlitePool,
    collection_id: CollectionId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM collection_items ci");
    push_content_rating_join(&mut builder, restriction, "ci.media_item_id");
    builder.push(" WHERE ci.collection_id = ");
    builder.push_bind(collection_id);
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Batch-count items per collection — one query instead of N.
///
/// Returns a map from collection_id → count. Collections with zero items are
/// omitted from the result.
pub async fn count_items_by_collection_ids(
    pool: &SqlitePool,
    collection_ids: &[CollectionId],
) -> Result<std::collections::HashMap<CollectionId, i64>, ModelError> {
    if collection_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let mut builder = sqlx::QueryBuilder::new(
        "SELECT collection_id, COUNT(*) FROM collection_items WHERE collection_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in collection_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(") GROUP BY collection_id");

    let rows: Vec<(CollectionId, i64)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().collect())
}

/// Reorder items in a collection by replacing the position of each item.
///
/// Takes a slice of (media_item_id, new_position) pairs. Each pair is
/// delegated to [`update_item_position`], which sends a `GenericUpdate`
/// through the WriteActor's high-priority channel. The actor drains queued
/// commands into a single transaction, so the whole reorder is applied
/// atomically when the commands are delivered together.
///
/// Does **not** verify that every `media_item_id` in `ordering` actually
/// belongs to `collection_id`. An id from a different collection, or a
/// nonexistent id, silently passes through — the UPDATE matches zero rows
/// and the transaction commits successfully. This is intentional:
/// caller-level validation belongs in the HTTP layer, not the repository.
pub async fn reorder_items(
    write_actor: &WriteActorHandle,
    collection_id: CollectionId,
    ordering: &[(ItemId, i64)],
) -> Result<(), ModelError> {
    if ordering.is_empty() {
        return Ok(());
    }

    for (media_item_id, position) in ordering {
        update_item_position(
            write_actor,
            &UpdateItemPosition {
                collection_id: collection_id.clone(),
                media_item_id: media_item_id.clone(),
                position: *position,
            },
        )
        .await?;
    }

    Ok(())
}
