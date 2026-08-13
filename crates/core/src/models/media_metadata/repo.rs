use super::model::MediaMetadata;
use crate::domain::ItemId;
use crate::models::error::ModelError;
use crate::parental::ContentRestriction;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

// ---------------------------------------------------------------------------
// MediaMetadata repository functions
// ---------------------------------------------------------------------------

/// Conditionally push `LEFT JOIN media_metadata mm` — a no-op when the user
/// is unrestricted (MAR-034). Must be called after the FROM clause and
/// before any WHERE conditions that reference `mm` columns.
///
/// `join_column` is the right-hand side of the JOIN, e.g. `"mi.id"` for
/// `media_items`, `"ci.media_item_id"` for `collection_items`.
///
/// Lives here (rather than in each listing repo) alongside
/// [`push_content_rating_filter`] — the single source of truth for the
/// enforcement predicate and its supporting JOIN (ADR-014).
pub fn push_content_rating_join(
    builder: &mut QueryBuilder<Sqlite>,
    restriction: Option<&ContentRestriction>,
    join_column: &str,
) {
    if restriction.is_some() {
        builder.push(" LEFT JOIN media_metadata mm ON mm.media_item_id = ");
        builder.push(join_column);
    }
}

/// Append the MAR-034 parental-controls predicate to an item-listing query.
///
/// `media_metadata.content_rating` is free text (MAR-023); the restriction's
/// allow-list is derived from the curated severity table in
/// [`crate::parental`]. Items with no rating pass (nothing to enforce);
/// items whose rating is a known string at or below the max pass; unknown or
/// above-max ratings are excluded (conservative default).
///
/// Must be called after the query already joins/aliases `media_metadata` as
/// `mm` (either via [`push_content_rating_join`] or a pre-existing JOIN for
/// other purposes like search/smart-playlists). Lives here because it filters
/// on this table's column — the single source of truth for the enforcement
/// predicate (ADR-014).
pub fn push_content_rating_filter(
    builder: &mut QueryBuilder<Sqlite>,
    restriction: Option<&ContentRestriction>,
) {
    let Some(restriction) = restriction else {
        return;
    };
    builder.push(" AND (mm.content_rating IS NULL OR UPPER(mm.content_rating) IN (");
    let mut separated = builder.separated(", ");
    for rating in restriction.allowed_ratings {
        separated.push_bind(*rating);
    }
    builder.push("))");
}

/// Find media metadata by the associated media item id.
pub async fn find_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<MediaMetadata, ModelError> {
    sqlx::query_as::<_, MediaMetadata>(
        "SELECT id, media_item_id, title, year, runtime, overview, poster_url, \
                    provider_id, provider, release_date, vote_average, vote_count, \
                    content_rating, needs_review, created_at, updated_at \
             FROM media_metadata WHERE media_item_id = ?1",
    )
    .bind(media_item_id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaMetadataNotFound(media_item_id.to_string()))
}

/// Find media metadata by media item id, returning `None` if absent.
///
/// This is the cache-check function: callers can use it to decide whether
/// to hit a provider without treating "not found" as an error condition.
pub async fn find_optional_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Option<MediaMetadata>, ModelError> {
    sqlx::query_as::<_, MediaMetadata>(
        "SELECT id, media_item_id, title, year, runtime, overview, poster_url, \
                    provider_id, provider, release_date, vote_average, vote_count, \
                    content_rating, needs_review, created_at, updated_at \
             FROM media_metadata WHERE media_item_id = ?1",
    )
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all metadata rows for the given media item IDs in a single query.
///
/// Returns an empty `Vec` when `ids` is empty — no query is executed.
pub async fn find_by_media_item_ids(
    pool: &SqlitePool,
    ids: &[ItemId],
) -> Result<Vec<MediaMetadata>, ModelError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut builder = sqlx::QueryBuilder::new(
        "SELECT id, media_item_id, title, year, runtime, overview, poster_url, \
             provider_id, provider, release_date, vote_average, vote_count, \
             content_rating, needs_review, created_at, updated_at \
             FROM media_metadata WHERE media_item_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");

    builder
        .build_query_as::<MediaMetadata>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete media metadata by media item id. Idempotent — returns `Ok(())`
/// even if no row exists.
pub async fn delete(
    write_actor: &WriteActorHandle,
    media_item_id: ItemId,
) -> Result<(), ModelError> {
    write_actor
        .delete(
            TableName::MediaMetadata,
            vec!["media_item_id"],
            vec![SqlValue::text(media_item_id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
