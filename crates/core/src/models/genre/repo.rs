use super::model::{FindItemsByGenreParams, Genre};
use crate::domain::{GenreId, ItemId, SeasonId, ShowId};
use crate::models::error::ModelError;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::parental::ContentRestriction;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Find a genre by its id.
pub async fn find_by_id(pool: &SqlitePool, id: GenreId) -> Result<Genre, ModelError> {
    sqlx::query_as::<_, Genre>(
        "SELECT id, name, created_at, updated_at \
             FROM genres WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::GenreNotFound(id.to_string()))
}

/// List all genres ordered by name.
pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Genre>, ModelError> {
    sqlx::query_as::<_, Genre>("SELECT id, name, created_at, updated_at FROM genres ORDER BY name")
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a genre by name (case-sensitive exact match).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Option<Genre>, ModelError> {
    sqlx::query_as::<_, Genre>(
        "SELECT id, name, created_at, updated_at \
             FROM genres WHERE name = ?1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find genres by exact names (case-sensitive, used after normalize_name).
/// Returns only the genres that exist — missing names are silently omitted.
///
/// Retained for tests / diagnostics; the write path reconciles genres by
/// provider id (Phase 7), not by name.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_names(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    names: &[String],
) -> Result<Vec<Genre>, ModelError> {
    if names.is_empty() {
        return Ok(vec![]);
    }
    use sqlx::QueryBuilder;
    let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT id, name, created_at, updated_at FROM genres WHERE name IN (",
    );
    let mut separated = qb.separated(",");
    for name in names {
        separated.push_bind(name);
    }
    separated.push_unseparated(")");
    qb.build_query_as::<Genre>()
        .fetch_all(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all genres tagged to a given media item.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_genres_for_item(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<Genre>, ModelError> {
    sqlx::query_as::<_, Genre>(
        "SELECT g.id, g.name, g.created_at, g.updated_at \
             FROM genres g \
             JOIN media_item_genres mig ON mig.genre_id = g.id \
             WHERE mig.media_item_id = ?1 \
             ORDER BY g.name",
    )
    .bind(media_item_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Genres aggregated across a show's episodes — the hero-chip counterpart of
/// the cast/crew rollup (the write path attaches a show's genres to each
/// matched episode, so the rollup is distinct genre ids across all of them).
pub async fn find_genres_for_show(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<Genre>, ModelError> {
    sqlx::query_as::<_, Genre>(
        "SELECT DISTINCT g.id, g.name, g.created_at, g.updated_at \
             FROM genres g \
             JOIN media_item_genres mig ON mig.genre_id = g.id \
             JOIN media_items mi ON mi.id = mig.media_item_id \
             WHERE mi.season_id IN (SELECT id FROM tv_seasons WHERE show_id = ?1) \
             ORDER BY g.name",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Genres aggregated across one season's episodes — the season-level
/// counterpart of [`find_genres_for_show`].
pub async fn find_genres_for_season(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Vec<Genre>, ModelError> {
    sqlx::query_as::<_, Genre>(
        "SELECT DISTINCT g.id, g.name, g.created_at, g.updated_at \
             FROM genres g \
             JOIN media_item_genres mig ON mig.genre_id = g.id \
             JOIN media_items mi ON mi.id = mig.media_item_id \
             WHERE mi.season_id = ?1 \
             ORDER BY g.name",
    )
    .bind(season_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Batch-fetch genres for multiple media items in a single JOIN query.
///
/// Returns a map from `media_item_id` → `Vec<Genre>` (ordered by name).
/// Items with no genres are omitted from the map — callers should treat a
/// missing key as an empty genre list.
pub async fn find_genres_for_items_batch(
    pool: &SqlitePool,
    media_item_ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, Vec<Genre>>, ModelError> {
    if media_item_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    use sqlx::QueryBuilder;

    let mut builder = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT mig.media_item_id, g.id, g.name, g.created_at, g.updated_at \
             FROM genres g \
             JOIN media_item_genres mig ON mig.genre_id = g.id \
             WHERE mig.media_item_id IN (",
    );
    let mut separated = builder.separated(",");
    for id in media_item_ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(") ORDER BY g.name");

    #[derive(Debug, sqlx::FromRow)]
    struct GenreJoin {
        media_item_id: ItemId,
        id: GenreId,
        name: String,
        created_at: i64,
        updated_at: i64,
    }

    let rows = builder
        .build_query_as::<GenreJoin>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let mut map: std::collections::HashMap<ItemId, Vec<Genre>> = std::collections::HashMap::new();
    for row in rows {
        map.entry(row.media_item_id).or_default().push(Genre {
            id: row.id,
            name: row.name,
            created_at: row.created_at,
            updated_at: row.updated_at,
        });
    }

    Ok(map)
}

/// Find media item ids tagged with a given genre, with pagination.
///
/// Returns the list of `media_item_id` values ordered by id. Ids are UUIDs
/// with no intrinsic ordering, so this order is deterministic but arbitrary
/// (lexicographic) — still stable across requests, which is all pagination
/// needs. This is a reverse-lookup: "which items have this genre?".
///
/// Returns an empty `Vec` if the genre exists but has no tagged items, or
/// if the genre id does not exist (callers should validate the genre id
/// separately if needed, and use [`count_items_by_genre`] to determine
/// the total for pagination metadata).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_item_ids_by_genre(
    pool: &SqlitePool,
    params: &FindItemsByGenreParams,
) -> Result<Vec<ItemId>, ModelError> {
    let rows: Vec<(ItemId,)> = sqlx::query_as(
        "SELECT media_item_id FROM media_item_genres \
             WHERE genre_id = ?1 ORDER BY media_item_id \
             LIMIT ?2 OFFSET ?3",
    )
    .bind(&params.genre_id)
    .bind(params.limit)
    .bind(params.offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// Return the count of media items tagged with a given genre.
///
/// `restriction` optionally excludes items whose content rating
/// exceeds the user's maximum, mirroring the genre items listing.
///
/// Note: the browse-entry counts the UI shows now come from
/// `media_item::count_genre_matches` + `count_genre_shows` (via
/// `GenreService`), which count non-episode items + distinct TV shows so a
/// show with many episodes never inflates the number. This legacy raw-tag
/// count (which counts `media_item_genres` rows, episodes included) is
/// retained only for internal callers that want the raw tag total.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn count_items_by_genre(
    pool: &SqlitePool,
    genre_id: GenreId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM media_item_genres mig");
    push_content_rating_join(&mut builder, restriction, "mig.media_item_id");
    builder.push(" WHERE mig.genre_id = ");
    builder.push_bind(genre_id);
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Delete a genre by its id.
///
/// Genre tags in `media_item_genres` are cascade-deleted automatically
/// (ON DELETE CASCADE on the FK). The `genres` row itself is removed.
/// This is idempotent — deleting a nonexistent genre returns `Ok(())`.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: GenreId) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::Genres,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    crate::models::provider_id::delete_for_entity(
        write_actor,
        crate::models::provider_id::ProviderIdEntity::Genre,
        &crate::models::provider_id::genre_ref(&id),
    )
    .await?;
    Ok(())
}
