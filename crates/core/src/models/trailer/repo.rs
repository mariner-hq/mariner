use super::model::Trailer;
use crate::domain::{ItemId, SeasonId, ShowId};
use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// Trailers attached to a media item (movies and episode files).
pub async fn find_by_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<Trailer>, ModelError> {
    sqlx::query_as::<_, Trailer>(
        "SELECT id, provider, provider_key, name, url, site, kind, is_official, \
                language, published_at \
         FROM media_item_trailers \
         WHERE media_item_id = ?1 ORDER BY created_at, id",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Trailers attached to a show.
pub async fn find_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<Trailer>, ModelError> {
    sqlx::query_as::<_, Trailer>(
        "SELECT id, provider, provider_key, name, url, site, kind, is_official, \
                language, published_at \
         FROM tv_show_trailers \
         WHERE show_id = ?1 ORDER BY created_at, id",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Trailers attached to a season.
pub async fn find_by_season_id(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Vec<Trailer>, ModelError> {
    sqlx::query_as::<_, Trailer>(
        "SELECT id, provider, provider_key, name, url, site, kind, is_official, \
                language, published_at \
         FROM tv_season_trailers \
         WHERE season_id = ?1 ORDER BY created_at, id",
    )
    .bind(season_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
