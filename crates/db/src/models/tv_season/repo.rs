use super::model::TvSeason;
use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{SeasonId, ShowId};
use sqlx::SqlitePool;

/// Whether any present episode of the season carries a `needs_review` flag —
/// drives the best-effort-match badge on the season-detail page.
pub async fn needs_review(pool: &SqlitePool, season_id: SeasonId) -> Result<bool, ModelError> {
    let row = sqlx::query_scalar!(
        "SELECT EXISTS (\
           SELECT 1 FROM media_items mi \
           JOIN media_metadata mm ON mm.media_item_id = mi.id \
           WHERE mi.season_id = ?1 AND mi.missing_since IS NULL AND mm.needs_review = 1\
         ) AS \"exists!: i64\"",
        season_id
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row != 0)
}

pub async fn find_by_id(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    id: SeasonId,
) -> Result<TvSeason, ModelError> {
    sqlx::query_as!(
        TvSeason,
        "SELECT id AS \"id!: SeasonId\", show_id AS \"show_id!: ShowId\", \
                season_number AS \"season_number!: i64\", provider_id AS \"provider_id?: String\", \
                poster_url AS \"poster_url?: String\", backdrop_url AS \"backdrop_url?: String\", \
                overview AS \"overview?: String\", name AS \"name?: String\", \
                year AS \"year?: i64\", air_date AS \"air_date?: i64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM tv_seasons WHERE id = ?1",
        &id
    )
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::TvSeasonNotFound(id.to_string()))
}

/// Load TV seasons by their ids, in no particular order. Returns an empty `Vec`
/// without querying when `ids` is empty.
pub async fn find_by_ids(
    pool: &sqlx::SqlitePool,
    ids: &[SeasonId],
) -> Result<Vec<TvSeason>, ModelError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, show_id, season_number, provider_id, \
             poster_url, backdrop_url, overview, name, year, air_date, created_at, updated_at \
             FROM tv_seasons WHERE id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");

    builder
        .build_query_as::<TvSeason>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all seasons belonging to a show, ordered by season_number.
pub async fn find_by_show_id(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    show_id: ShowId,
) -> Result<Vec<TvSeason>, ModelError> {
    sqlx::query_as!(
        TvSeason,
        "SELECT id AS \"id!: SeasonId\", show_id AS \"show_id!: ShowId\", \
                season_number AS \"season_number!: i64\", provider_id AS \"provider_id?: String\", \
                poster_url AS \"poster_url?: String\", backdrop_url AS \"backdrop_url?: String\", \
                overview AS \"overview?: String\", name AS \"name?: String\", \
                year AS \"year?: i64\", air_date AS \"air_date?: i64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM tv_seasons WHERE show_id = ?1 ORDER BY season_number",
        show_id
    )
    .fetch_all(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Load all seasons of a set of shows, grouped by show id and ordered by season
/// number. An empty `show_ids` returns an empty map without querying.
pub async fn find_by_show_ids(
    pool: &sqlx::SqlitePool,
    show_ids: &[ShowId],
) -> Result<std::collections::HashMap<ShowId, Vec<TvSeason>>, ModelError> {
    if show_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, show_id, season_number, provider_id, \
             poster_url, backdrop_url, overview, name, year, air_date, created_at, updated_at \
             FROM tv_seasons WHERE show_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in show_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(") ORDER BY season_number");

    let seasons: Vec<TvSeason> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let mut by_show: std::collections::HashMap<ShowId, Vec<TvSeason>> =
        std::collections::HashMap::new();
    for season in seasons {
        by_show
            .entry(season.show_id.clone())
            .or_default()
            .push(season);
    }
    Ok(by_show)
}

pub async fn find_by_show_id_and_season_number(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    show_id: ShowId,
    season_number: i64,
) -> Result<Option<TvSeason>, ModelError> {
    sqlx::query_as!(
        TvSeason,
        "SELECT id AS \"id!: SeasonId\", show_id AS \"show_id!: ShowId\", \
                season_number AS \"season_number!: i64\", provider_id AS \"provider_id?: String\", \
                poster_url AS \"poster_url?: String\", backdrop_url AS \"backdrop_url?: String\", \
                overview AS \"overview?: String\", name AS \"name?: String\", \
                year AS \"year?: i64\", air_date AS \"air_date?: i64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM tv_seasons WHERE show_id = ?1 AND season_number = ?2",
        show_id,
        season_number
    )
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete a TV season by its id; a foreign-key violation surfaces as
/// `DatabaseError` (e.g. the season still has linked media items — `RESTRICT`).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: SeasonId) -> Result<(), ModelError> {
    // `tv_season_trailers.season_id` is FK-RESTRICT on tv_seasons, so clear
    // trailers before removing the season row.
    write_actor
        .delete(
            WritePriority::High,
            TableName::TvSeasonTrailers,
            vec!["season_id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    write_actor
        .delete(
            WritePriority::High,
            TableName::TvSeasons,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    crate::models::provider_id::delete_for_entity(
        write_actor,
        crate::models::provider_id::ProviderIdEntity::Season,
        &crate::models::provider_id::season_ref(&id),
    )
    .await?;
    crate::models::provider_score::delete_for_entity(
        write_actor,
        crate::models::provider_score::ScoreEntity::Season,
        &crate::models::provider_id::season_ref(&id),
    )
    .await?;
    Ok(())
}
