use super::model::{CachedImageRow, MediaImage};
use crate::domain::{ImageId, ItemId, PersonId, SeasonId, ShowId};
use crate::models::error::ModelError;
use crate::util;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::SqlitePool;

/// Images attached to a media item (movies, music, and episode files).
/// The art picker (ADR-068 Phase 5) lists every variant through this.
pub async fn find_by_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<MediaImage>, ModelError> {
    sqlx::query_as::<_, MediaImage>(
        "SELECT id, kind, provider, url, width, height, language, score, sort, \
                content_type, cached_at, cached_size, created_at, updated_at \
         FROM media_item_images \
         WHERE media_item_id = ?1 ORDER BY sort, created_at, id",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Images attached to a show.
/// The Phase-5 art picker (ADR-068) lists every variant through this.
#[allow(dead_code)]
pub async fn find_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<MediaImage>, ModelError> {
    sqlx::query_as::<_, MediaImage>(
        "SELECT id, kind, provider, url, width, height, language, score, sort, \
                content_type, cached_at, cached_size, created_at, updated_at \
         FROM tv_show_images \
         WHERE show_id = ?1 ORDER BY sort, created_at, id",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Images attached to a season.
/// The Phase-5 art picker (ADR-068) lists every variant through this.
#[allow(dead_code)]
pub async fn find_by_season_id(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Vec<MediaImage>, ModelError> {
    sqlx::query_as::<_, MediaImage>(
        "SELECT id, kind, provider, url, width, height, language, score, sort, \
                content_type, cached_at, cached_size, created_at, updated_at \
         FROM tv_season_images \
         WHERE season_id = ?1 ORDER BY sort, created_at, id",
    )
    .bind(season_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The best (highest-scoring, then highest-resolution) image of a kind for a
/// media item — the cache/proxy route's origin-URL source for items.
pub async fn find_best_item_kind(
    pool: &SqlitePool,
    media_item_id: ItemId,
    kind: &str,
) -> Result<Option<MediaImage>, ModelError> {
    sqlx::query_as::<_, MediaImage>(
        "SELECT id, kind, provider, url, width, height, language, score, sort, \
                content_type, cached_at, cached_size, created_at, updated_at \
         FROM media_item_images \
         WHERE media_item_id = ?1 AND kind = ?2 \
         ORDER BY score IS NULL, score DESC, width IS NULL, width DESC, sort, created_at \
         LIMIT 1",
    )
    .bind(media_item_id)
    .bind(kind)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The column referencing the artwork's subject in each artwork table — the
/// item/show/season/person the artwork belongs to (all four share one row
/// shape). The image service never deals with user accounts, so "subject"
/// is unambiguous here.
fn subject_column(table: TableName) -> Option<&'static str> {
    match table {
        TableName::MediaItemImages => Some("media_item_id"),
        TableName::TvShowImages => Some("show_id"),
        TableName::TvSeasonImages => Some("season_id"),
        TableName::PeopleImages => Some("person_id"),
        _ => None,
    }
}

/// Create an artwork row on first serve for a subject whose artwork exists
/// only in its stored URL columns (`poster_url` / `backdrop_url`), with no
/// provider artwork row yet — so the artwork fills and caches like any
/// provider row. Returns the new row's id; the caller fills it.
///
/// Provider `stored` (distinct from the metadata `fallback` provider used
/// when enrichment degrades) + score 0 keep the row below any real provider
/// row that arrives later; `UNIQUE(subject, kind, url)` makes concurrent
/// first-serves idempotent. Writes go through the WriteActor like every
/// other write (ADR-014).
pub async fn materialize_stored_artwork(
    wa: &WriteActorHandle,
    table: TableName,
    subject_id: &str,
    kind: &str,
    url: &str,
) -> Result<ImageId, ModelError> {
    let Some(subject_column) = subject_column(table) else {
        return Err(ModelError::DatabaseError(
            "artwork table has no subject column".to_owned(),
        ));
    };
    let id = ImageId::new();
    let now = util::now_secs()?;
    wa.upsert(
        WritePriority::Low,
        table,
        vec![
            "id",
            subject_column,
            "kind",
            "provider",
            "url",
            "score",
            "sort",
            "created_at",
            "updated_at",
        ],
        vec![
            SqlValue::text(id.to_string()),
            SqlValue::text(subject_id.to_owned()),
            SqlValue::text(kind.to_owned()),
            SqlValue::text("stored"),
            SqlValue::text(url.to_owned()),
            SqlValue::real(0.0),
            SqlValue::integer(0),
            SqlValue::integer(now),
            SqlValue::integer(now),
        ],
        vec![subject_column, "kind", "url"],
        vec!["score", "updated_at"],
    )
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(id)
}

/// The best image of a kind for a show — the cache/proxy route's origin-URL
/// source for shows.
pub async fn find_best_show_kind(
    pool: &SqlitePool,
    show_id: ShowId,
    kind: &str,
) -> Result<Option<MediaImage>, ModelError> {
    sqlx::query_as::<_, MediaImage>(
        "SELECT id, kind, provider, url, width, height, language, score, sort, \
                content_type, cached_at, cached_size, created_at, updated_at \
         FROM tv_show_images \
         WHERE show_id = ?1 AND kind = ?2 \
         ORDER BY score IS NULL, score DESC, width IS NULL, width DESC, sort, created_at \
         LIMIT 1",
    )
    .bind(show_id)
    .bind(kind)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The best image of a kind for a season — the cache/proxy route's origin-URL
/// source for seasons.
pub async fn find_best_season_kind(
    pool: &SqlitePool,
    season_id: SeasonId,
    kind: &str,
) -> Result<Option<MediaImage>, ModelError> {
    sqlx::query_as::<_, MediaImage>(
        "SELECT id, kind, provider, url, width, height, language, score, sort, \
                content_type, cached_at, cached_size, created_at, updated_at \
         FROM tv_season_images \
         WHERE season_id = ?1 AND kind = ?2 \
         ORDER BY score IS NULL, score DESC, width IS NULL, width DESC, sort, created_at \
         LIMIT 1",
    )
    .bind(season_id)
    .bind(kind)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The best image of a kind for a person — the cache/proxy route's origin-URL
/// source for people (headshots, ADR-068). People carry a single headshot
/// today; the same best-of-kind ordering keeps future variant kinds working.
pub async fn find_best_person_kind(
    pool: &SqlitePool,
    person_id: PersonId,
    kind: &str,
) -> Result<Option<MediaImage>, ModelError> {
    sqlx::query_as::<_, MediaImage>(
        "SELECT id, kind, provider, url, width, height, language, score, sort, \
                content_type, cached_at, cached_size, created_at, updated_at \
         FROM people_images \
         WHERE person_id = ?1 AND kind = ?2 \
         ORDER BY score IS NULL, score DESC, width IS NULL, width DESC, sort, created_at \
         LIMIT 1",
    )
    .bind(person_id)
    .bind(kind)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// A media item's image row by row id — the art-picker variant routes verify
/// the row belongs to the item before serving/promoting it (ADR-068 Phase 5).
pub async fn find_by_id_and_item(
    pool: &SqlitePool,
    image_id: ImageId,
    media_item_id: ItemId,
) -> Result<Option<MediaImage>, ModelError> {
    sqlx::query_as::<_, MediaImage>(
        "SELECT id, kind, provider, url, width, height, language, score, sort, \
                content_type, cached_at, cached_size, created_at, updated_at \
         FROM media_item_images \
         WHERE id = ?1 AND media_item_id = ?2",
    )
    .bind(image_id)
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// A cached row's content-type by table + row id — re-read after a
/// concurrent cache fill whose write-actor update may not have landed yet
/// (the image proxy's narrow race, ADR-068). Unknown tables yield `None`.
pub async fn find_content_type(
    pool: &SqlitePool,
    table: TableName,
    image_id: ImageId,
) -> Result<Option<String>, ModelError> {
    let sql = match table {
        TableName::MediaItemImages => "SELECT content_type FROM media_item_images WHERE id = ?1",
        TableName::TvShowImages => "SELECT content_type FROM tv_show_images WHERE id = ?1",
        TableName::TvSeasonImages => "SELECT content_type FROM tv_season_images WHERE id = ?1",
        TableName::PeopleImages => "SELECT content_type FROM people_images WHERE id = ?1",
        _ => return Ok(None),
    };
    sqlx::query_as::<_, (Option<String>,)>(sql)
        .bind(image_id)
        .fetch_optional(pool)
        .await
        .map(|row| row.and_then(|(content_type,)| content_type))
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

// -- maintenance sweep reads (ADR-068 Phase 4) -------------------------------
//
// `ImageMaintenance` reconstructs cache paths from (subject_id, kind) and needs
// every cached row across the three tables — one projection query per table.

/// Every cached `media_item_images` row.
pub async fn find_cached_items(pool: &SqlitePool) -> Result<Vec<CachedImageRow>, ModelError> {
    sqlx::query_as::<_, CachedImageRow>(
        "SELECT id, media_item_id AS subject_id, kind, cached_at, cached_size \
         FROM media_item_images WHERE cached_at IS NOT NULL",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every cached `tv_show_images` row.
pub async fn find_cached_shows(pool: &SqlitePool) -> Result<Vec<CachedImageRow>, ModelError> {
    sqlx::query_as::<_, CachedImageRow>(
        "SELECT id, show_id AS subject_id, kind, cached_at, cached_size \
         FROM tv_show_images WHERE cached_at IS NOT NULL",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every cached `tv_season_images` row.
pub async fn find_cached_seasons(pool: &SqlitePool) -> Result<Vec<CachedImageRow>, ModelError> {
    sqlx::query_as::<_, CachedImageRow>(
        "SELECT id, season_id AS subject_id, kind, cached_at, cached_size \
         FROM tv_season_images WHERE cached_at IS NOT NULL",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Every cached `people_images` row — the maintenance sweep's fourth table
/// (headshots, ADR-068).
pub async fn find_cached_people(pool: &SqlitePool) -> Result<Vec<CachedImageRow>, ModelError> {
    sqlx::query_as::<_, CachedImageRow>(
        "SELECT id, person_id AS subject_id, kind, cached_at, cached_size \
         FROM people_images WHERE cached_at IS NOT NULL",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
