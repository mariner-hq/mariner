use super::model::MediaMetadata;
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{ItemId, MediaMetadataId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Conditionally push `LEFT JOIN media_metadata mm` (no-op when unrestricted);
/// must come after the FROM clause and before any WHERE referencing `mm`.
/// `join_column` is the right-hand side of the JOIN, e.g. `"mi.id"`.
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

/// Append the parental-controls predicate for a caller-supplied rating column
/// (e.g. `mm.content_rating` or `ts.content_rating`): unrated rows pass, a known
/// rating at or below the max passes, and unknown/above-max is excluded. `column`
/// is internal SQL the query already has in scope.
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

/// Push the restriction predicate against `media_metadata.content_rating`; the
/// query must already join/alias it as `mm`.
pub fn push_content_rating_filter(
    builder: &mut QueryBuilder<Sqlite>,
    restriction: Option<&ContentRestriction>,
) {
    push_content_rating_filter_on(builder, restriction, "mm.content_rating");
}

/// Conditionally push the `media_items` → `tv_seasons` → `tv_shows` chain so an
/// episode listing enforces the SHOW's rating (series are rated at show level).
/// Callers follow with [`push_content_rating_filter_on`] against
/// `"{alias}_show.content_rating"`; no-op when unrestricted.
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
    sqlx::query_as!(
        MediaMetadata,
        "SELECT id AS \"id!: MediaMetadataId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                title AS \"title!: String\", \
                year AS \"year?: i64\", \
                runtime AS \"runtime?: i64\", \
                overview AS \"overview?: String\", \
                poster_url AS \"poster_url?: String\", \
                backdrop_url AS \"backdrop_url?: String\", \
                provider_id AS \"provider_id?: String\", \
                provider AS \"provider?: String\", \
                release_date AS \"release_date?: String\", \
                vote_average AS \"vote_average?: f64\", \
                vote_count AS \"vote_count?: i64\", \
                content_rating AS \"content_rating?: String\", \
                needs_review AS \"needs_review!: bool\", \
                tagline AS \"tagline?: String\", \
                status AS \"status?: String\", \
                original_language AS \"original_language?: String\", \
                original_country AS \"original_country?: String\", \
                budget AS \"budget?: i64\", \
                revenue AS \"revenue?: i64\", \
                mariner_score AS \"mariner_score?: f64\", \
                mariner_popularity AS \"mariner_popularity?: f64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM media_metadata WHERE media_item_id = ?1",
        media_item_id.clone()
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaMetadataNotFound(media_item_id.to_string()))
}

/// Find metadata by media item id, `None` if absent — the cache-check path that
/// decides whether to hit a provider without treating "not found" as an error.
pub async fn find_optional_by_media_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Option<MediaMetadata>, ModelError> {
    sqlx::query_as!(
        MediaMetadata,
        "SELECT id AS \"id!: MediaMetadataId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                title AS \"title!: String\", \
                year AS \"year?: i64\", \
                runtime AS \"runtime?: i64\", \
                overview AS \"overview?: String\", \
                poster_url AS \"poster_url?: String\", \
                backdrop_url AS \"backdrop_url?: String\", \
                provider_id AS \"provider_id?: String\", \
                provider AS \"provider?: String\", \
                release_date AS \"release_date?: String\", \
                vote_average AS \"vote_average?: f64\", \
                vote_count AS \"vote_count?: i64\", \
                content_rating AS \"content_rating?: String\", \
                needs_review AS \"needs_review!: bool\", \
                tagline AS \"tagline?: String\", \
                status AS \"status?: String\", \
                original_language AS \"original_language?: String\", \
                original_country AS \"original_country?: String\", \
                budget AS \"budget?: i64\", \
                revenue AS \"revenue?: i64\", \
                mariner_score AS \"mariner_score?: f64\", \
                mariner_popularity AS \"mariner_popularity?: f64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM media_metadata WHERE media_item_id = ?1",
        media_item_id
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// All metadata rows for the given media item ids in one query; empty `ids` skips
/// the query.
pub async fn find_by_media_item_ids<'a>(
    pool: impl sqlx::Executor<'a, Database = sqlx::Sqlite>,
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

/// Count non-episode metadata rows flagged `needs_review`; episodes roll up into
/// their show instead.
pub async fn count_needs_review(pool: &SqlitePool) -> Result<i64, ModelError> {
    let count = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         WHERE mm.needs_review = 1 AND mi.season_id IS NULL",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(count)
}

/// Count non-episode metadata rows written as a filename-title fallback — items a
/// failed enrichment left with a bare title; episodes roll up into their show.
pub async fn count_fallback_metadata(pool: &SqlitePool) -> Result<i64, ModelError> {
    let count = sqlx::query_scalar!(
        "SELECT COUNT(*) AS \"count!: i64\" FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         WHERE mm.provider = 'fallback' AND mi.season_id IS NULL AND mm.needs_review = 0",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(count)
}

/// Write a filename-title fallback row for an item. The write refreshes an absent
/// row or one that is already a fallback; a verified/provider row is preserved.
/// Returns whether the fallback was written (`false` means the existing row kept
/// priority).
pub async fn upsert_fallback_title(
    write_actor: &WriteActorHandle,
    media_item_id: ItemId,
    title: String,
    needs_review: bool,
) -> Result<bool, ModelError> {
    let rows = write_actor
        .upsert_fallback_title(media_item_id, title, needs_review)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows > 0)
}

/// Delete metadata by media item id; idempotent — `Ok` even if no row exists.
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
