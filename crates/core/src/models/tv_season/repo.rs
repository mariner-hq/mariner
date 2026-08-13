use super::model::TvSeason;
use crate::domain::{SeasonId, ShowId};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle};
use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// TvSeason repository functions
// ---------------------------------------------------------------------------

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
