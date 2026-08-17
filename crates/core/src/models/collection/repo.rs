use super::model::{Collection, CollectionItem, NewCollection, NewCollectionItem};
use crate::domain::{CollectionId, CollectionItemId, ItemId, ShowId, UserId};
use crate::models::error::ModelError;
use crate::models::media_item::SearchMatch;
use crate::models::media_metadata::{
    push_content_rating_filter, push_content_rating_filter_on, push_content_rating_join,
};
use crate::parental::ContentRestriction;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use std::collections::{HashMap, HashSet};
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

/// Add a media item or TV show to a collection at the given position.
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
                "position",
                "created_at",
            ],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.collection_id.to_string()),
                SqlValue::opt_text(new.media_item_id.as_ref().map(|v| v.to_string())),
                SqlValue::opt_text(new.show_id.as_ref().map(|v| v.to_string())),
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
        show_id: new.show_id.clone(),
        position: new.position,
        created_at: new.created_at,
    })
}

/// Remove a media item from a collection by its id.
///
/// Idempotent — returns `Ok(())` even if the row does not exist.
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
            ))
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let rows = rx
        .await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows > 0)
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

/// Find all memberships in a collection, ordered by position.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_items_by_collection_id(
    pool: &SqlitePool,
    collection_id: CollectionId,
) -> Result<Vec<CollectionItem>, ModelError> {
    sqlx::query_as::<_, CollectionItem>(
        "SELECT id, collection_id, media_item_id, show_id, position, created_at \
         FROM collection_items WHERE collection_id = ?1 ORDER BY position",
    )
    .bind(collection_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The next append position for a collection (max position + 1, or 0 when
/// the collection is empty) — appended memberships never collide with an
/// existing position.
pub async fn next_position(
    pool: &SqlitePool,
    collection_id: CollectionId,
) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COALESCE(MAX(position), -1) + 1 FROM collection_items \
         WHERE collection_id = ?1",
    )
    .bind(collection_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Find a collection's members as a mixed items+shows union — the items
/// branch is non-episode members, the shows branch is shows with a direct
/// membership or any episode membership (episodes collapse into their show).
/// Ordered by membership position, paginated. `restriction` excludes
/// restricted rows at the query layer.
pub async fn find_mixed_by_collection_id_paginated(
    pool: &SqlitePool,
    collection_id: CollectionId,
    offset: i64,
    limit: i64,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<SearchMatch>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT 'item' AS result_kind, mi.id AS result_id, ci.position AS sort_key \
         FROM collection_items ci \
         JOIN media_items mi ON mi.id = ci.media_item_id",
    );
    push_content_rating_join(&mut builder, restriction, "ci.media_item_id");
    builder.push(" WHERE ci.collection_id = ");
    builder.push_bind(collection_id.clone());
    builder.push(" AND mi.season_id IS NULL");
    push_content_rating_filter(&mut builder, restriction);
    builder.push(
        " UNION ALL \
         SELECT 'show' AS result_kind, ts.id AS result_id, MIN(membership.position) AS sort_key \
         FROM tv_shows ts \
         JOIN ( \
             SELECT ci.show_id AS show_id, ci.position AS position \
             FROM collection_items ci \
             WHERE ci.collection_id = ",
    );
    builder.push_bind(collection_id.clone());
    builder.push(
        " AND ci.show_id IS NOT NULL \
             UNION ALL \
             SELECT tvs.show_id AS show_id, ci.position AS position \
             FROM collection_items ci \
             JOIN media_items mi ON mi.id = ci.media_item_id \
             JOIN tv_seasons tvs ON tvs.id = mi.season_id \
             WHERE ci.collection_id = ",
    );
    builder.push_bind(collection_id);
    builder.push(") membership ON membership.show_id = ts.id");
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");
    builder.push(
        " GROUP BY ts.id \
         ORDER BY sort_key, result_kind, result_id \
         LIMIT ",
    );
    builder.push_bind(limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);

    builder
        .build_query_as::<SearchMatch>()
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

/// Count the members of a collection as the UI shows them: non-episode items
/// plus whole shows (episodes collapse into their show, so a collection that
/// holds five episodes of one show counts as one).
/// `restriction` optionally excludes restricted rows.
pub async fn count_items_by_collection_id(
    pool: &SqlitePool,
    collection_id: CollectionId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let (items, shows) = tokio::try_join!(
        count_item_members_by_collection_id(pool, collection_id.clone(), restriction),
        count_shows_by_collection_id(pool, collection_id, restriction),
    )?;
    Ok(items + shows)
}

/// Non-episode item members of a collection.
pub async fn count_item_members_by_collection_id(
    pool: &SqlitePool,
    collection_id: CollectionId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM collection_items ci \
         JOIN media_items mi ON mi.id = ci.media_item_id",
    );
    push_content_rating_join(&mut builder, restriction, "ci.media_item_id");
    builder.push(" WHERE ci.collection_id = ");
    builder.push_bind(collection_id);
    builder.push(" AND mi.season_id IS NULL");
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Show members of a collection: direct show memberships plus shows reachable
/// through any episode membership.
pub async fn count_shows_by_collection_id(
    pool: &SqlitePool,
    collection_id: CollectionId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(DISTINCT ts.id) FROM tv_shows ts \
         WHERE (EXISTS (SELECT 1 FROM collection_items ci \
                        WHERE ci.collection_id = ",
    );
    builder.push_bind(collection_id.clone());
    builder.push(
        " AND ci.show_id = ts.id) \
            OR EXISTS (SELECT 1 FROM collection_items ci2 \
                       JOIN media_items mi ON mi.id = ci2.media_item_id \
                       JOIN tv_seasons tvs ON tvs.id = mi.season_id \
                       WHERE ci2.collection_id = ",
    );
    builder.push_bind(collection_id);
    builder.push(" AND tvs.show_id = ts.id))");
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Batch-count members per collection — one query per membership kind,
/// merged. Collections with zero members are omitted from the result.
pub async fn count_items_by_collection_ids(
    pool: &SqlitePool,
    collection_ids: &[CollectionId],
) -> Result<HashMap<CollectionId, i64>, ModelError> {
    if collection_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let mut counts: HashMap<CollectionId, i64> = HashMap::new();

    // Non-episode item memberships.
    let mut builder = sqlx::QueryBuilder::new(
        "SELECT ci.collection_id, COUNT(*) FROM collection_items ci \
         JOIN media_items mi ON mi.id = ci.media_item_id \
         WHERE mi.season_id IS NULL AND ci.collection_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in collection_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(") GROUP BY ci.collection_id");
    let rows: Vec<(CollectionId, i64)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    for (id, count) in rows {
        *counts.entry(id).or_insert(0) += count;
    }

    // Direct show memberships.
    let mut builder = sqlx::QueryBuilder::new(
        "SELECT collection_id, COUNT(*) FROM collection_items \
         WHERE show_id IS NOT NULL AND collection_id IN (",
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
    for (id, count) in rows {
        *counts.entry(id).or_insert(0) += count;
    }

    // Shows reached through episode memberships (collapsed).
    let mut builder = sqlx::QueryBuilder::new(
        "SELECT ci.collection_id, COUNT(DISTINCT tvs.show_id) \
         FROM collection_items ci \
         JOIN media_items mi ON mi.id = ci.media_item_id \
         JOIN tv_seasons tvs ON tvs.id = mi.season_id \
         WHERE mi.season_id IS NOT NULL AND ci.collection_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in collection_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(") GROUP BY ci.collection_id");
    let rows: Vec<(CollectionId, i64)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    for (id, count) in rows {
        *counts.entry(id).or_insert(0) += count;
    }

    Ok(counts)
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
