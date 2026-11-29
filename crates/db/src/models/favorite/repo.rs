use super::model::UserFavorite;
use crate::models::error::ModelError;
use crate::models::media_item::{push_library_filter, push_metadata_present_item};
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{ItemId, LibraryId, UserFavoriteId, UserId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use tokio::sync::oneshot;

/// Find a single favorite row by its (user, item) pair, if it exists.
///
/// The pair is unique (`UNIQUE(user_id, media_item_id)`), so this returns
/// at most one row. Used by [`is_favorited`] and as the fallback read in
/// [`add`] when a duplicate pair triggers the UNIQUE constraint.
async fn find_by_user_and_item(
    pool: &SqlitePool,
    user_id: UserId,
    media_item_id: ItemId,
) -> Result<Option<UserFavorite>, ModelError> {
    sqlx::query_as::<_, UserFavorite>(
        "SELECT id, user_id, media_item_id, created_at \
         FROM user_favorites WHERE user_id = ?1 AND media_item_id = ?2",
    )
    .bind(user_id)
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Add a (user, media item) pair to the user's watchlist.
///
/// Idempotent: if the pair is already favorited, the existing row is
/// returned unchanged instead of erroring. The no-op was chosen over a
/// duplicate rejection because the watchlist button is a toggle — adding
/// something twice is not an error — and the schema's
/// `UNIQUE(user_id, media_item_id)` constraint still guarantees a single
/// row per pair.
///
/// `created_at` is bound by the repository via `now_secs`, matching the
/// pattern used by `metadata_override::apply_override`.
///
/// The write goes through the single-writer `WriteActor` as a plain
/// `GenericInsert` (no `OR IGNORE`), so a duplicate pair surfaces as a
/// `UNIQUE` constraint error; we catch that and read the existing row back
/// via [`find_by_user_and_item`]. A FOREIGN KEY violation (unknown user or
/// media item) still surfaces as `DatabaseError`.
pub async fn add(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    user_id: UserId,
    media_item_id: ItemId,
) -> Result<UserFavorite, ModelError> {
    let now = crate::util::now_secs()?;
    let id = UserFavoriteId::new();

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericInsert {
            table: TableName::UserFavorites,
            columns: vec!["id", "user_id", "media_item_id", "created_at"],
            values: vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(user_id.to_string()),
                SqlValue::text(media_item_id.to_string()),
                SqlValue::integer(now),
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    match rx.await {
        Ok(Ok(_)) => Ok(UserFavorite {
            id,
            user_id,
            media_item_id,
            created_at: now,
        }),
        Ok(Err(e)) => {
            if e.is_unique_violation() {
                // Duplicate pair — the plain INSERT hit the
                // UNIQUE(user_id, media_item_id) constraint. Return the
                // pre-existing row instead of erroring (toggle no-op).
                find_by_user_and_item(pool, user_id.clone(), media_item_id.clone())
                    .await?
                    .ok_or_else(|| {
                        ModelError::UserFavoriteNotFound(format!(
                            "user {user_id}, item {media_item_id}"
                        ))
                    })
            } else {
                Err(ModelError::DatabaseError(e.to_string()))
            }
        }
        Err(_) => Err(ModelError::DatabaseError("write actor stopped".to_string())),
    }
}

/// Remove a (user, media item) pair from the user's watchlist.
///
/// Idempotent — returns `Ok()` even if the pair was never favorited.
pub async fn remove(
    write_actor: &WriteActorHandle,
    user_id: UserId,
    media_item_id: ItemId,
) -> Result<(), ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::GenericDelete {
            table: TableName::UserFavorites,
            filter_columns: vec!["user_id", "media_item_id"],
            filter_values: vec![
                SqlValue::text(user_id.to_string()),
                SqlValue::text(media_item_id.to_string()),
            ],
            reply: tx,
        })
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// List all of a user's favorites, most recently added first.
///
/// Rows created within the same second are ordered by their (arbitrary)
/// UUID — the relative order of same-second favorites is unspecified.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn list_for_user(
    pool: &SqlitePool,
    user_id: UserId,
) -> Result<Vec<UserFavorite>, ModelError> {
    sqlx::query_as::<_, UserFavorite>(
        "SELECT id, user_id, media_item_id, created_at \
         FROM user_favorites WHERE user_id = ?1 \
         ORDER BY created_at DESC, id DESC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Whether the given (user, media item) pair is currently favorited.
///
/// Read by [`crate::models::favorite`] consumers through the service layer
/// (`FavoriteService::is_favorited`) and by this crate's tests.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn is_favorited(
    pool: &SqlitePool,
    user_id: UserId,
    media_item_id: ItemId,
) -> Result<bool, ModelError> {
    find_by_user_and_item(pool, user_id, media_item_id)
        .await
        .map(|favorite| favorite.is_some())
}

/// Count the number of favorites a user has.
/// `restriction` optionally excludes restricted items.
pub async fn count_by_user_id(
    pool: &SqlitePool,
    user_id: UserId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM user_favorites f");
    push_content_rating_join(&mut builder, restriction, "f.media_item_id");
    push_present_join(&mut builder);
    builder.push(" WHERE f.user_id = ");
    builder.push_bind(user_id);
    push_content_rating_filter(&mut builder, restriction);
    push_library_filter(&mut builder, allowed, "mi");
    push_metadata_present_item(&mut builder);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Join the favorited item's row so the viewer's library grants and the
/// presentability predicate can filter it. Always joined (an
/// unscoped/admin viewer still needs `mi` for presentability).
fn push_present_join(builder: &mut QueryBuilder<Sqlite>) {
    builder.push(" JOIN media_items mi ON mi.id = f.media_item_id");
}

/// List a user's favorites, most recently added first, with offset/limit
/// pagination — used when the watchlist may be large. `restriction`
/// optionally excludes restricted items at the query layer.
pub async fn list_for_user_paginated(
    pool: &SqlitePool,
    user_id: UserId,
    offset: i64,
    limit: i64,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<Vec<UserFavorite>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT f.id, f.user_id, f.media_item_id, f.created_at \
         FROM user_favorites f",
    );
    push_content_rating_join(&mut builder, restriction, "f.media_item_id");
    push_present_join(&mut builder);
    builder.push(" WHERE f.user_id = ");
    builder.push_bind(user_id);
    push_content_rating_filter(&mut builder, restriction);
    push_library_filter(&mut builder, allowed, "mi");
    push_metadata_present_item(&mut builder);
    builder.push(" ORDER BY f.created_at DESC, f.id DESC LIMIT ");
    builder.push_bind(limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);

    builder
        .build_query_as::<UserFavorite>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Return the subset of `item_ids` that the user has favorited.
///
/// One bounded `IN` query instead of loading the user's entire watchlist per
/// item listing — the batch companion to [`is_favorited`] used by the shared
/// item-enrichment path to stamp `ItemResponse.favorited`.
pub async fn find_favorited_item_ids(
    pool: &SqlitePool,
    user_id: UserId,
    item_ids: &[ItemId],
) -> Result<std::collections::HashSet<ItemId>, ModelError> {
    if item_ids.is_empty() {
        return Ok(std::collections::HashSet::new());
    }

    let mut builder =
        sqlx::QueryBuilder::new("SELECT media_item_id FROM user_favorites WHERE user_id = ");
    builder.push_bind(user_id);
    builder.push(" AND media_item_id IN (");
    let mut separated = builder.separated(", ");
    for id in item_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");

    let rows: Vec<(ItemId,)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().map(|r| r.0).collect())
}
