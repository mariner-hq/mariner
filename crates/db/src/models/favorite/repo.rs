use super::model::UserFavorite;
use crate::models::error::ModelError;
use crate::models::media_item::{push_library_filter, push_metadata_present_item};
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand};
use crate::{ItemId, LibraryId, UserFavoriteId, UserId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use tokio::sync::oneshot;

/// The unique (user, item) pair, if present. Also the fallback read in [`add`].
async fn find_by_user_and_item(
    pool: &SqlitePool,
    user_id: UserId,
    media_item_id: ItemId,
) -> Result<Option<UserFavorite>, ModelError> {
    sqlx::query_as!(
        UserFavorite,
        "SELECT id AS \"id!: UserFavoriteId\", \
                user_id AS \"user_id!: UserId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                created_at AS \"created_at!: i64\" \
         FROM user_favorites WHERE user_id = ?1 AND media_item_id = ?2",
        user_id,
        media_item_id
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
}

/// Add a pair to the watchlist. Idempotent: a duplicate returns the existing row
/// rather than erroring, because the button is a toggle — a UNIQUE violation is
/// caught and re-read, while a FOREIGN KEY violation still surfaces.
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
        .map_err(ModelError::from)?;

    match rx.await {
        Ok(Ok(_)) => Ok(UserFavorite {
            id,
            user_id,
            media_item_id,
            created_at: now,
        }),
        Ok(Err(e)) => {
            if e.is_unique_violation() {
                // Duplicate pair: return the pre-existing row (toggle no-op).
                find_by_user_and_item(pool, user_id.clone(), media_item_id.clone())
                    .await?
                    .ok_or_else(|| {
                        ModelError::UserFavoriteNotFound(format!(
                            "user {user_id}, item {media_item_id}"
                        ))
                    })
            } else {
                Err(ModelError::from(e))
            }
        }
        Err(_) => Err(ModelError::WriteUnavailable(
            "write actor stopped".to_string(),
        )),
    }
}

/// Remove a pair from the watchlist. Idempotent.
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
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// A user's favorites, newest first; rows created in the same second come back
/// in unspecified order.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn list_for_user(
    pool: &SqlitePool,
    user_id: UserId,
) -> Result<Vec<UserFavorite>, ModelError> {
    sqlx::query_as!(
        UserFavorite,
        "SELECT id AS \"id!: UserFavoriteId\", \
                user_id AS \"user_id!: UserId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                created_at AS \"created_at!: i64\" \
         FROM user_favorites WHERE user_id = ?1 \
         ORDER BY created_at DESC, id DESC",
        user_id
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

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

/// Count a user's favorites, excluding restricted items when `restriction` is
/// set.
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
        .map_err(ModelError::from)?;
    Ok(row.0)
}

/// Join the favorited item's row so library grants and presentability can filter
/// it. Always joined, because an unscoped viewer still needs `mi`.
fn push_present_join(builder: &mut QueryBuilder<Sqlite>) {
    builder.push(" JOIN media_items mi ON mi.id = f.media_item_id");
}

/// A user's favorites, newest first, paginated; `restriction` filters at the
/// query layer.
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
        .map_err(ModelError::from)
}

/// The subset of `item_ids` the user has favorited — one bounded IN query
/// instead of loading the whole watchlist for every item listing.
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
        .map_err(ModelError::from)?;

    Ok(rows.into_iter().map(|r| r.0).collect())
}
