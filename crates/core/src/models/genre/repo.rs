use super::model::{FindItemsByGenreParams, Genre, MediaItemGenre, NewGenre, NewMediaItemGenre};
use crate::domain::{GenreId, ItemId, MediaItemGenreId};
use crate::models::error::ModelError;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::parental::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

// ---------------------------------------------------------------------------
// Genre repository functions
// ---------------------------------------------------------------------------

/// Insert a new genre and return the full row with its generated id.
///
/// # Errors
///
/// Returns `DatabaseError` if a genre with the same `name` already exists
/// (violates the `UNIQUE(name)` constraint).
pub async fn insert(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    new: &NewGenre,
) -> Result<Genre, ModelError> {
    let id = GenreId::new();
    sqlx::query_as::<_, Genre>(
        "INSERT INTO genres (id, name, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4) \
             RETURNING id, name, created_at, updated_at",
    )
    .bind(id)
    .bind(&new.name)
    .bind(new.created_at)
    .bind(new.updated_at)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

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

/// Find a genre by name (case-insensitive), returning `None` if no match.
/// Used by the enrichment pipeline to avoid duplicates from providers with
/// inconsistent casing.
pub async fn find_by_name_case_insensitive(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    name: &str,
) -> Result<Option<Genre>, ModelError> {
    sqlx::query_as::<_, Genre>(
        "SELECT id, name, created_at, updated_at FROM genres WHERE LOWER(name) = LOWER(?1)",
    )
    .bind(name)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find genres by exact names (case-sensitive, used after normalize_name).
/// Returns only the genres that exist — missing names are silently omitted.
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

/// Insert multiple genres in a single query. Returns all inserted rows with
/// their generated IDs. Caller must ensure names are unique (no UNIQUE violations).
pub async fn insert_batch(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    genres: &[NewGenre],
) -> Result<Vec<Genre>, ModelError> {
    if genres.is_empty() {
        return Ok(vec![]);
    }
    use sqlx::QueryBuilder;
    let mut qb =
        QueryBuilder::<sqlx::Sqlite>::new("INSERT INTO genres (id, name, created_at, updated_at) ");
    qb.push_values(genres.iter(), |mut b, g| {
        b.push_bind(GenreId::new());
        b.push_bind(&g.name);
        b.push_bind(g.created_at);
        b.push_bind(g.updated_at);
    });
    qb.push(" RETURNING id, name, created_at, updated_at");
    qb.build_query_as::<Genre>()
        .fetch_all(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Tag multiple media items with genres in a single query. Caller must
/// ensure no duplicate (media_item_id, genre_id) pairs.
pub async fn tag_items_batch(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    tags: &[NewMediaItemGenre],
) -> Result<(), ModelError> {
    if tags.is_empty() {
        return Ok(());
    }
    use sqlx::QueryBuilder;
    let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
        "INSERT INTO media_item_genres (id, media_item_id, genre_id, created_at) ",
    );
    qb.push_values(tags.iter(), |mut b, t| {
        b.push_bind(MediaItemGenreId::new());
        b.push_bind(&t.media_item_id);
        b.push_bind(&t.genre_id);
        b.push_bind(t.created_at);
    });
    qb.build()
        .execute(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Delete a genre by its id.
///
/// Genre tags in `media_item_genres` are cascade-deleted automatically
/// (ON DELETE CASCADE on the FK). The `genres` row itself is removed.
/// This is idempotent — deleting a nonexistent genre returns `Ok(())`.
pub async fn delete(pool: &SqlitePool, id: GenreId) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM genres WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

// ---------------------------------------------------------------------------
// Join operations (media_item_genres)
// ---------------------------------------------------------------------------

/// Tag a media item with a genre. Inserts a row into `media_item_genres`.
///
/// # Errors
///
/// Returns `DatabaseError` if the same `(media_item_id, genre_id)` pair
/// already exists (violates the `UNIQUE(media_item_id, genre_id)` constraint).
pub async fn tag_item(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    new: &NewMediaItemGenre,
) -> Result<MediaItemGenre, ModelError> {
    let id = MediaItemGenreId::new();
    sqlx::query_as::<_, MediaItemGenre>(
        "INSERT INTO media_item_genres (id, media_item_id, genre_id, created_at) \
             VALUES (?1, ?2, ?3, ?4) \
             RETURNING id, media_item_id, genre_id, created_at",
    )
    .bind(id)
    .bind(&new.media_item_id)
    .bind(&new.genre_id)
    .bind(new.created_at)
    .fetch_one(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Remove a genre tag from a media item.
///
/// Returns `Ok(true)` if a row was actually deleted, `Ok(false)` if no
/// matching tag existed (idempotent).
pub async fn untag_item(
    pool: &SqlitePool,
    media_item_id: ItemId,
    genre_id: GenreId,
) -> Result<bool, ModelError> {
    let result = sqlx::query(
        "DELETE FROM media_item_genres \
             WHERE media_item_id = ?1 AND genre_id = ?2",
    )
    .bind(media_item_id)
    .bind(genre_id)
    .execute(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(result.rows_affected() > 0)
}

/// Clear all genre tags for a media item — used before re-enrichment to
/// replace stale entries with fresh provider data (MAR-024).
pub async fn clear_genres_for_item(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    media_item_id: ItemId,
) -> Result<(), ModelError> {
    sqlx::query("DELETE FROM media_item_genres WHERE media_item_id = ?1")
        .bind(media_item_id)
        .execute(executor)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Find all genres tagged to a given media item.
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
/// `restriction` (MAR-034) optionally excludes items whose content rating
/// exceeds the user's maximum, mirroring the genre items listing.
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

/// Batch-count tagged items for multiple genres in a single GROUP BY query.
///
/// Returns a map from `genre_id` → count. Genres with zero tagged items are
/// omitted from the map — callers should treat a missing key as count 0.
pub async fn count_items_by_genres_batch(
    pool: &SqlitePool,
    genre_ids: &[GenreId],
) -> Result<std::collections::HashMap<GenreId, i64>, ModelError> {
    if genre_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    use sqlx::QueryBuilder;

    let mut builder = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT genre_id, COUNT(*) as \"count\" FROM media_item_genres WHERE genre_id IN (",
    );
    let mut separated = builder.separated(",");
    for id in genre_ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(") GROUP BY genre_id");

    #[derive(Debug, sqlx::FromRow)]
    struct GenreCount {
        genre_id: GenreId,
        count: i64,
    }

    let rows: Vec<GenreCount> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let mut map = std::collections::HashMap::new();
    for row in rows {
        map.insert(row.genre_id, row.count);
    }

    Ok(map)
}
