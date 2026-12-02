use super::model::MediaMetadata;
use crate::ItemId;
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Conditionally push `LEFT JOIN media_metadata mm` — a no-op when the user
/// is unrestricted. Must be called after the FROM clause and
/// before any WHERE conditions that reference `mm` columns.
///
/// `join_column` is the right-hand side of the JOIN, e.g. `"mi.id"` for
/// `media_items`, `"ci.media_item_id"` for `collection_items`.
///
/// Lives here (rather than in each listing repo) alongside
/// [`push_content_rating_filter`] — the single source of truth for the
/// enforcement predicate and its supporting JOIN.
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

/// Append the parental-controls predicate to an item-listing query.
///
/// `media_metadata.content_rating` is free text; the restriction's
/// allow-list is derived from the curated severity table in
/// [`crate::parental`]. Items with no rating pass (nothing to enforce);
/// items whose rating is a known string at or below the max pass; unknown or
/// above-max ratings are excluded (conservative default).
///
/// Push the restriction predicate for a caller-supplied rating column
/// expression (e.g. `mm.content_rating` or `ts.content_rating`). `column` is
/// internal SQL — callers pass a hardcoded expression that the query already
/// has in scope. Lives here as the single source of truth for the
/// enforcement predicate.
pub fn push_content_rating_filter_on(
    builder: &mut QueryBuilder<Sqlite>,
    restriction: Option<&ContentRestriction>,
    column: &str,
) {
    let Some(restriction) = restriction else {
        return;
    };
    builder.push(" AND (");
    builder.push(column);
    builder.push(" IS NULL OR UPPER(");
    builder.push(column);
    builder.push(") IN (");
    let mut separated = builder.separated(", ");
    for rating in restriction.allowed_ratings {
        separated.push_bind(*rating);
    }
    builder.push("))");
}

/// Push the restriction predicate against `media_metadata.content_rating`.
///
/// Must be called after the query already joins/aliases `media_metadata` as
/// `mm` (either via [`push_content_rating_join`] or a pre-existing JOIN for
/// other purposes like search/smart-playlists).
pub fn push_content_rating_filter(
    builder: &mut QueryBuilder<Sqlite>,
    restriction: Option<&ContentRestriction>,
) {
    push_content_rating_filter_on(builder, restriction, "mm.content_rating");
}

/// Conditionally push the `media_items` → `tv_seasons` → `tv_shows` chain so a
/// listing of episodes can enforce the SHOW's rating: series are rated at the
/// show level, so the item-level predicate alone lets a restricted show's
/// episodes through. `item_column` is the item id the chain starts from,
/// `alias` prefixes the three joined tables; callers follow with
/// [`push_content_rating_filter_on`] against `"{alias}_show.content_rating"`.
/// Same placement contract as [`push_content_rating_join`]; no-op when
/// unrestricted.
pub fn push_episode_show_rating_join(
    builder: &mut QueryBuilder<Sqlite>,
    restriction: Option<&ContentRestriction>,
    item_column: &str,
    alias: &str,
) {
    if restriction.is_none() {
        return;
    }
    builder.push(" LEFT JOIN media_items ");
    builder.push(alias);
    builder.push("_item ON ");
    builder.push(alias);
    builder.push("_item.id = ");
    builder.push(item_column);
    builder.push(" LEFT JOIN tv_seasons ");
    builder.push(alias);
    builder.push("_season ON ");
    builder.push(alias);
    builder.push("_season.id = ");
    builder.push(alias);
    builder.push("_item.season_id LEFT JOIN tv_shows ");
    builder.push(alias);
    builder.push("_show ON ");
    builder.push(alias);
    builder.push("_show.id = ");
    builder.push(alias);
    builder.push("_season.show_id");
}

/// Find media metadata by the associated media item id.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<MediaMetadata, ModelError> {
    sqlx::query_as::<_, MediaMetadata>(
        "SELECT id, media_item_id, title, year, runtime, overview, poster_url, \
                    backdrop_url, provider_id, provider, release_date, vote_average, vote_count, \
                    content_rating, needs_review, tagline, status, original_language, original_country, budget, revenue, mariner_score, mariner_popularity, created_at, updated_at \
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
                    backdrop_url, provider_id, provider, release_date, vote_average, vote_count, \
                    content_rating, needs_review, tagline, status, original_language, original_country, budget, revenue, mariner_score, mariner_popularity, created_at, updated_at \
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
             backdrop_url, provider_id, provider, release_date, vote_average, vote_count, \
             content_rating, needs_review, tagline, status, original_language, original_country, budget, revenue, mariner_score, mariner_popularity, created_at, updated_at \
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

/// Count non-episode metadata rows flagged `needs_review` — the admin health
/// check's needs-review media-items bucket. Episodes (rows whose `media_items`
/// row has a `season_id`) are excluded; TV shows roll up separately via
/// [`crate::models::tv_show::count_needs_review_shows`].
pub async fn count_needs_review(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         WHERE mm.needs_review = 1 AND mi.season_id IS NULL",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Count non-episode metadata rows written as a filename-title fallback
/// (`provider = 'fallback'`) — items a failed enrichment left with a bare
/// title, surfaced in the admin health check so they can be re-matched.
/// Episodes are excluded; TV shows roll up separately via
/// [`crate::models::tv_show::count_fallback_shows`].
pub async fn count_fallback_metadata(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         WHERE mm.provider = 'fallback' AND mi.season_id IS NULL AND mm.needs_review = 0",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Delete media metadata by media item id. Idempotent — returns `Ok()`
/// even if no row exists.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete(
    write_actor: &WriteActorHandle,
    media_item_id: ItemId,
) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::MediaMetadata,
            vec!["media_item_id"],
            vec![SqlValue::text(media_item_id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
