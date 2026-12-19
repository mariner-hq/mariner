use super::model::Trailer;
use crate::models::error::ModelError;
use crate::{ItemId, SeasonId, ShowId, TrailerId};
use sqlx::SqlitePool;

pub async fn find_by_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<Trailer>, ModelError> {
    sqlx::query_as!(
        Trailer,
        "SELECT id AS \"id!: TrailerId\", \
                provider AS \"provider!: String\", \
                provider_key AS \"provider_key!: String\", \
                name AS \"name?: String\", \
                url AS \"url?: String\", \
                site AS \"site?: String\", \
                kind AS \"kind?: String\", \
                is_official AS \"is_official?: i64\", \
                language AS \"language?: String\", \
                published_at AS \"published_at?: i64\" \
         FROM media_item_trailers \
         WHERE media_item_id = ?1 ORDER BY created_at, id",
        media_item_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn find_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<Trailer>, ModelError> {
    sqlx::query_as!(
        Trailer,
        "SELECT id AS \"id!: TrailerId\", \
                provider AS \"provider!: String\", \
                provider_key AS \"provider_key!: String\", \
                name AS \"name?: String\", \
                url AS \"url?: String\", \
                site AS \"site?: String\", \
                kind AS \"kind?: String\", \
                is_official AS \"is_official?: i64\", \
                language AS \"language?: String\", \
                published_at AS \"published_at?: i64\" \
         FROM tv_show_trailers \
         WHERE show_id = ?1 ORDER BY created_at, id",
        show_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn find_by_season_id(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Vec<Trailer>, ModelError> {
    sqlx::query_as!(
        Trailer,
        "SELECT id AS \"id!: TrailerId\", \
                provider AS \"provider!: String\", \
                provider_key AS \"provider_key!: String\", \
                name AS \"name?: String\", \
                url AS \"url?: String\", \
                site AS \"site?: String\", \
                kind AS \"kind?: String\", \
                is_official AS \"is_official?: i64\", \
                language AS \"language?: String\", \
                published_at AS \"published_at?: i64\" \
         FROM tv_season_trailers \
         WHERE season_id = ?1 ORDER BY created_at, id",
        season_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
