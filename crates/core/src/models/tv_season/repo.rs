use super::model::{NewTvSeason, TvSeason};
use crate::domain::{SeasonId, ShowId};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle};
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// TvSeason repository functions
// ---------------------------------------------------------------------------

/// Insert a new TV season and return the full row with its generated id.
pub async fn insert(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    new: &NewTvSeason,
) -> Result<TvSeason, ModelError> {
    let id = SeasonId::new();
    sqlx::query_as::<_, TvSeason>(
        "INSERT INTO tv_seasons (id, show_id, season_number, provider_id, \
             poster_url, overview, name, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, NULL, NULL, NULL, ?5, ?6) \
             RETURNING id, show_id, season_number, provider_id, \
             poster_url, overview, name, created_at, updated_at",
    )
    .bind(id)
    .bind(&new.show_id)
    .bind(new.season_number)
    .bind(&new.provider_id)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a TV season by its id.
pub async fn find_by_id(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    id: SeasonId,
) -> Result<TvSeason, ModelError> {
    sqlx::query_as::<_, TvSeason>(
        "SELECT id, show_id, season_number, provider_id, \
             poster_url, overview, name, created_at, updated_at \
             FROM tv_seasons WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::TvSeasonNotFound(id.to_string()))
}

/// Find all seasons belonging to a show, ordered by season_number.
pub async fn find_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<TvSeason>, ModelError> {
    sqlx::query_as::<_, TvSeason>(
        "SELECT id, show_id, season_number, provider_id, \
             poster_url, overview, name, created_at, updated_at \
             FROM tv_seasons WHERE show_id = ?1 ORDER BY season_number",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a TV season by show id and season number, returning `None` if no match.
pub async fn find_by_show_id_and_season_number(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    show_id: ShowId,
    season_number: i64,
) -> Result<Option<TvSeason>, ModelError> {
    sqlx::query_as::<_, TvSeason>(
        "SELECT id, show_id, season_number, provider_id, \
             poster_url, overview, name, created_at, updated_at \
             FROM tv_seasons WHERE show_id = ?1 AND season_number = ?2",
    )
    .bind(show_id)
    .bind(season_number)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Update a season's metadata fields (poster, overview, name).
pub async fn update_metadata(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    id: SeasonId,
    poster_url: Option<&str>,
    overview: Option<&str>,
    name: Option<&str>,
) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;
    sqlx::query(
        "UPDATE tv_seasons SET poster_url = ?2, overview = ?3, name = ?4, \
             updated_at = ?5 WHERE id = ?1",
    )
    .bind(&id)
    .bind(poster_url)
    .bind(overview)
    .bind(name)
    .bind(now)
    .execute(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete a TV season by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the season still has linked media_items — `ON DELETE RESTRICT`).
pub async fn delete(write_actor: &WriteActorHandle, id: SeasonId) -> Result<(), ModelError> {
    write_actor
        .delete(
            TableName::TvSeasons,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
