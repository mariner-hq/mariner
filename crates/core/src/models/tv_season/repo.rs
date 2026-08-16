use super::model::TvSeason;
use crate::domain::{SeasonId, ShowId};
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::SqlitePool;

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
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    show_id: ShowId,
) -> Result<Vec<TvSeason>, ModelError> {
    sqlx::query_as::<_, TvSeason>(
        "SELECT id, show_id, season_number, provider_id, \
             poster_url, overview, name, created_at, updated_at \
             FROM tv_seasons WHERE show_id = ?1 ORDER BY season_number",
    )
    .bind(show_id)
    .fetch_all(executor)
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
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: SeasonId) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::TvSeasons,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// A health-check row for a TV season: the season id and a display label.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct SeasonHealthItem {
    pub id: SeasonId,
    /// Display label — the season name when set, else the parent show's title
    /// (fallback "Season {n}" would need the show title; the label is built
    /// in the service from this row's joined data).
    pub title: Option<String>,
    /// Parent show title for context ("Show — Season 2").
    pub show_title: String,
    pub season_number: i64,
}

/// Seasons missing provider metadata (`name IS NULL`) — the health page's
/// seasons bucket. Ordered newest first, capped like the other buckets.
pub async fn find_missing_metadata(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<SeasonHealthItem>, ModelError> {
    sqlx::query_as::<_, SeasonHealthItem>(
        "SELECT ts.id AS id, ts.name AS title, s.title AS show_title, \
                ts.season_number AS season_number \
         FROM tv_seasons ts \
         JOIN tv_shows s ON s.id = ts.show_id \
         WHERE ts.name IS NULL \
         ORDER BY ts.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count seasons missing provider metadata (`name IS NULL`).
pub async fn count_missing_metadata(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tv_seasons WHERE name IS NULL")
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}
