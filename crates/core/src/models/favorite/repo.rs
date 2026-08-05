use super::model::UserFavorite;
use crate::domain::{ItemId, UserFavoriteId, UserId};
use crate::models::error::ModelError;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::parental::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Find a single favorite row by its (user, item) pair, if it exists.
///
/// The pair is unique (`UNIQUE(user_id, media_item_id)`), so this returns
/// at most one row. Used by [`is_favorited`] and as the fallback read in
/// [`add`] when an `INSERT OR IGNORE` skips a duplicate.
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
/// returned unchanged instead of erroring. MAR-022 chose the no-op over a
/// duplicate rejection because the watchlist button is a toggle — adding
/// something twice is not an error — and the schema's
/// `UNIQUE(user_id, media_item_id)` constraint still guarantees a single
/// row per pair.
///
/// `created_at` is bound by the repository via `now_secs`, matching the
/// pattern used by `metadata_override::apply_override`.
///
/// Returns `DatabaseError` if the user or media item does not exist —
/// `INSERT OR IGNORE` does not suppress FOREIGN KEY violations (SQLite: the
/// ON CONFLICT clause does not apply to FOREIGN KEY constraints).
pub async fn add(
    pool: &SqlitePool,
    user_id: UserId,
    media_item_id: ItemId,
) -> Result<UserFavorite, ModelError> {
    let now = crate::util::now_secs()?;
    let id = UserFavoriteId::new();

    let inserted = sqlx::query_as::<_, UserFavorite>(
        "INSERT OR IGNORE INTO user_favorites (id, user_id, media_item_id, created_at) \
         VALUES (?1, ?2, ?3, ?4) \
         RETURNING id, user_id, media_item_id, created_at",
    )
    .bind(id)
    .bind(user_id.clone())
    .bind(media_item_id.clone())
    .bind(now)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if let Some(favorite) = inserted {
        return Ok(favorite);
    }

    // Duplicate pair — `RETURNING` yields no row for the ignored insert, so
    // return the pre-existing row. Absent only in a (theoretical) concurrent
    // remove-between-insert-and-read race.
    find_by_user_and_item(pool, user_id.clone(), media_item_id.clone())
        .await?
        .ok_or_else(|| {
            ModelError::UserFavoriteNotFound(format!("user {user_id}, item {media_item_id}"))
        })
}

/// Remove a (user, media item) pair from the user's watchlist.
///
/// Idempotent — returns `Ok(())` even if the pair was never favorited.
pub async fn remove(
    pool: &SqlitePool,
    user_id: UserId,
    media_item_id: ItemId,
) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM user_favorites WHERE user_id = ?1 AND media_item_id = ?2")
        .bind(user_id)
        .bind(media_item_id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

/// List all of a user's favorites, most recently added first.
///
/// Rows created within the same second are ordered by their (arbitrary)
/// UUID — the relative order of same-second favorites is unspecified.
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
/// `restriction` (MAR-034) optionally excludes restricted items.
pub async fn count_by_user_id(
    pool: &SqlitePool,
    user_id: UserId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM user_favorites f");
    push_content_rating_join(&mut builder, restriction, "f.media_item_id");
    builder.push(" WHERE f.user_id = ");
    builder.push_bind(user_id);
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// List a user's favorites, most recently added first, with offset/limit
/// pagination — used when the watchlist may be large. `restriction`
/// (MAR-034) optionally excludes restricted items at the query layer.
pub async fn list_for_user_paginated(
    pool: &SqlitePool,
    user_id: UserId,
    offset: i64,
    limit: i64,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<UserFavorite>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT f.id, f.user_id, f.media_item_id, f.created_at \
         FROM user_favorites f",
    );
    push_content_rating_join(&mut builder, restriction, "f.media_item_id");
    builder.push(" WHERE f.user_id = ");
    builder.push_bind(user_id);
    push_content_rating_filter(&mut builder, restriction);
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
