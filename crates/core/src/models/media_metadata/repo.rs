use super::model::{MediaMetadata, NewMediaMetadata, UpdateMediaMetadata, UpsertMetadata};
use crate::domain::{ItemId, MediaMetadataId};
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

/// Insert a new media metadata row and return the full row with its generated id.
pub async fn insert(
    pool: &SqlitePool,
    new: &NewMediaMetadata,
) -> Result<MediaMetadata, ModelError> {
    let id = MediaMetadataId::new();
    sqlx::query_as::<_, MediaMetadata>(
        "INSERT INTO media_metadata \
             (id, media_item_id, title, year, runtime, overview, poster_url, \
              provider_id, provider, release_date, vote_average, vote_count, \
              content_rating, needs_review, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
             RETURNING id, media_item_id, title, year, runtime, overview, poster_url, \
                       provider_id, provider, release_date, vote_average, vote_count, \
                       content_rating, needs_review, created_at, updated_at",
    )
    .bind(id)
    .bind(new.media_item_id())
    .bind(new.title())
    .bind(new.year())
    .bind(new.runtime())
    .bind(new.overview())
    .bind(new.poster_url())
    .bind(new.provider_id())
    .bind(new.provider())
    .bind(new.release_date())
    .bind(new.vote_average())
    .bind(new.vote_count())
    .bind(new.content_rating())
    .bind(new.needs_review())
    .bind(new.created_at())
    .bind(new.updated_at())
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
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

/// Update all metadata fields for a media item and return the updated row.
/// Returns `MediaMetadataNotFound` if no row exists for the given media_item_id.
pub async fn update(
    pool: &SqlitePool,
    fields: &UpdateMediaMetadata,
) -> Result<MediaMetadata, ModelError> {
    let now = crate::util::now_secs()?;

    let result = sqlx::query(
        "UPDATE media_metadata SET \
             title = ?1, year = ?2, runtime = ?3, overview = ?4, poster_url = ?5, \
             provider_id = ?6, provider = ?7, release_date = ?8, vote_average = ?9, \
             vote_count = ?10, content_rating = ?11, needs_review = ?12, updated_at = ?13 \
             WHERE media_item_id = ?14",
    )
    .bind(&fields.title)
    .bind(fields.year)
    .bind(fields.runtime)
    .bind(&fields.overview)
    .bind(&fields.poster_url)
    .bind(&fields.provider_id)
    .bind(&fields.provider)
    .bind(&fields.release_date)
    .bind(fields.vote_average)
    .bind(fields.vote_count)
    .bind(&fields.content_rating)
    .bind(fields.needs_review)
    .bind(now)
    .bind(fields.media_item_id.clone())
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if result.rows_affected() == 0 {
        return Err(ModelError::MediaMetadataNotFound(
            fields.media_item_id.to_string(),
        ));
    }

    find_by_media_item_id(pool, fields.media_item_id.clone()).await
}

/// Upsert provider-sourced metadata for a media item.
///
/// Inserts a new `media_metadata` row if none exists for the given
/// `media_item_id`, or replaces the existing row with the provider's values.
/// Never touches `metadata_overrides` — manual overrides always survive
/// a re-fetch (verified by `upsert_does_not_touch_existing_overrides`).
///
/// The `needs_review` flag follows the same replace-convention: a re-fetch
/// that auto-resolved unambiguously clears a stale needs_review flag.
///
/// The `excluded` pseudo-table in the `ON CONFLICT` clause refers to the
/// values proposed for insertion, so the UPDATE branch sets every
/// provider-sourced column to the new values while leaving `created_at`
/// (unchanged) and `metadata_overrides` (separate table) intact.
pub async fn upsert_from_provider(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    params: UpsertMetadata<'_>,
) -> Result<MediaMetadata, ModelError> {
    let now = crate::util::now_secs()?;

    let id = MediaMetadataId::new();
    sqlx::query_as::<_, MediaMetadata>(
        "INSERT INTO media_metadata \
             (id, media_item_id, title, year, runtime, overview, poster_url, \
              provider_id, provider, release_date, vote_average, vote_count, \
              content_rating, needs_review, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16) \
             ON CONFLICT(media_item_id) DO UPDATE SET \
             title = excluded.title, \
             year = excluded.year, \
             runtime = excluded.runtime, \
             overview = excluded.overview, \
             poster_url = excluded.poster_url, \
             provider_id = excluded.provider_id, \
             provider = excluded.provider, \
             release_date = excluded.release_date, \
             vote_average = excluded.vote_average, \
             vote_count = excluded.vote_count, \
             content_rating = excluded.content_rating, \
             needs_review = excluded.needs_review, \
             updated_at = excluded.updated_at \
             RETURNING id, media_item_id, title, year, runtime, overview, poster_url, \
                       provider_id, provider, release_date, vote_average, vote_count, \
                       content_rating, needs_review, created_at, updated_at",
    )
    .bind(id)
    .bind(params.media_item_id)
    .bind(&params.metadata.title)
    .bind(params.metadata.year)
    .bind(params.metadata.runtime)
    .bind(&params.metadata.overview)
    .bind(&params.metadata.poster_url)
    .bind(Some(&params.metadata.provider_id))
    .bind(Some(&params.metadata.provider))
    .bind(&params.metadata.release_date)
    .bind(params.metadata.vote_average)
    .bind(params.metadata.vote_count)
    .bind(params.metadata.content_rating.as_deref())
    .bind(params.needs_review)
    .bind(now)
    .bind(now)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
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
