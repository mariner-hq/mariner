use super::model::MediaImage;
use crate::domain::{ItemId, SeasonId, ShowId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// Images attached to a media item (movies, music, and episode files).
/// The Phase-5 art picker (ADR-068) lists every variant through this.
#[cfg_attr(not(test), allow(dead_code))]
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
#[cfg_attr(not(test), allow(dead_code))]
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
#[cfg_attr(not(test), allow(dead_code))]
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
