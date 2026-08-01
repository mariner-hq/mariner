use super::model::UserFavorite;
use crate::domain::{ItemId, UserId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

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

    let inserted = sqlx::query_as::<_, UserFavorite>(
        "INSERT OR IGNORE INTO user_favorites (user_id, media_item_id, created_at) \
         VALUES (?1, ?2, ?3) \
         RETURNING id, user_id, media_item_id, created_at",
    )
    .bind(user_id)
    .bind(media_item_id)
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
    find_by_user_and_item(pool, user_id, media_item_id)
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
