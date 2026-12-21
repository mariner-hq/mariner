use super::model::{FindItemsByGenreParams, Genre, GenreArtwork};
use crate::models::error::ModelError;
use crate::models::media_item::push_library_filter;
use crate::models::media_metadata::{
    push_content_rating_filter, push_content_rating_filter_on, push_content_rating_join,
};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{GenreId, ItemId, LibraryId, SeasonId, ShowId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqliteConnection, SqlitePool};

/// One representative artwork subject per genre: items are preferred over shows,
/// and the pick orders by the entity id's random tail — stable across reloads,
/// but neither the newest nor the alphabetically first. A genre with no
/// poster-bearing entry is absent from the map.
pub async fn representative_artwork(
    pool: &SqlitePool,
    genre_ids: &[GenreId],
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<std::collections::HashMap<GenreId, GenreArtwork>, ModelError> {
    if genre_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    #[derive(sqlx::FromRow)]
    struct Row {
        genre_id: GenreId,
        subject_kind: String,
        subject_id: String,
    }

    // The pick orders by the random tail of the entity's UUID — never `rowid`,
    // which SQLite may renumber (VACUUM), and never the time-ordered prefix,
    // which would always pick the oldest entry.
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT genre_id, subject_kind, subject_id FROM ( \
             SELECT mig.genre_id AS genre_id, 'item' AS subject_kind, mi.id AS subject_id, \
                    ROW_NUMBER() OVER (PARTITION BY mig.genre_id \
                        ORDER BY substr(mi.id, -12)) AS rn \
             FROM media_item_genres mig \
             JOIN media_items mi ON mi.id = mig.media_item_id \
             JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE mi.season_id IS NULL AND mm.poster_url IS NOT NULL AND mig.genre_id IN (",
    );
    push_genre_id_list(&mut builder, genre_ids);
    builder.push(")");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
    builder.push(
        " UNION ALL \
          SELECT mig.genre_id, 'show' AS subject_kind, ts.id AS subject_id, \
                 ROW_NUMBER() OVER (PARTITION BY mig.genre_id \
                     ORDER BY substr(ts.id, -12)) AS rn \
          FROM media_item_genres mig \
          JOIN media_items mi ON mi.id = mig.media_item_id \
          JOIN tv_seasons tvs ON tvs.id = mi.season_id \
          JOIN tv_shows ts ON ts.id = tvs.show_id \
          WHERE ts.poster_url IS NOT NULL AND mig.genre_id IN (",
    );
    push_genre_id_list(&mut builder, genre_ids);
    builder.push(")");
    push_library_filter(&mut builder, allowed, "ts");
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");
    // Items win the tie when a genre has both (the card wants a movie still).
    builder.push(") WHERE rn = 1 ORDER BY genre_id, (subject_kind = 'item') DESC");

    let rows: Vec<Row> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let mut artwork = std::collections::HashMap::new();
    for row in rows {
        // The query selects exactly one of the two kinds; anything else is a
        // query bug, not data the caller can see.
        let subject = if row.subject_kind == "show" {
            GenreArtwork::Show(crate::ShowId::parse_str(&row.subject_id)?)
        } else {
            GenreArtwork::Item(crate::ItemId::parse_str(&row.subject_id)?)
        };
        artwork.entry(row.genre_id).or_insert(subject);
    }
    Ok(artwork)
}

fn push_genre_id_list(builder: &mut QueryBuilder<Sqlite>, genre_ids: &[GenreId]) {
    let mut separated = builder.separated(", ");
    for id in genre_ids {
        separated.push_bind(id);
    }
}

/// Row shape for the write path's one-shot genre key index.
#[derive(Debug, sqlx::FromRow)]
pub struct GenreIdKey {
    pub id: GenreId,
    pub key: String,
}

/// All genre ids and keys on the WriteActor connection, for canonical
/// reconciliation without a per-genre query.
pub async fn find_all_id_keys_on(
    conn: &mut SqliteConnection,
) -> Result<Vec<GenreIdKey>, ModelError> {
    sqlx::query_as!(
        GenreIdKey,
        "SELECT id AS \"id!: GenreId\", key AS \"key!: String\" FROM genres"
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn find_by_id(pool: &SqlitePool, id: GenreId) -> Result<Genre, ModelError> {
    sqlx::query_as!(
        Genre,
        "SELECT id AS \"id!: GenreId\", \
                key AS \"key!: String\", \
                name AS \"name!: String\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
             FROM genres WHERE id = ?1",
        &id
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::GenreNotFound(id.to_string()))
}

pub async fn find_by_key(pool: &SqlitePool, key: &str) -> Result<Option<Genre>, ModelError> {
    sqlx::query_as!(
        Genre,
        "SELECT id AS \"id!: GenreId\", \
                key AS \"key!: String\", \
                name AS \"name!: String\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
             FROM genres WHERE key = ?1",
        key
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Genre>, ModelError> {
    sqlx::query_as!(
        Genre,
        "SELECT id AS \"id!: GenreId\", \
                key AS \"key!: String\", \
                name AS \"name!: String\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM genres ORDER BY name"
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find a genre by its exact (case-sensitive) name.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Option<Genre>, ModelError> {
    sqlx::query_as!(
        Genre,
        "SELECT id AS \"id!: GenreId\", \
                key AS \"key!: String\", \
                name AS \"name!: String\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
             FROM genres WHERE name = ?1",
        name
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Genres matching any of the exact names; missing names are silently omitted.
/// Tests and diagnostics only — the write path reconciles genres by provider id.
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
        "SELECT id, key, name, created_at, updated_at FROM genres WHERE name IN (",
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

// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_genres_for_item(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<Genre>, ModelError> {
    sqlx::query_as!(
        Genre,
        "SELECT g.id AS \"id!: GenreId\", \
                g.key AS \"key!: String\", \
                g.name AS \"name!: String\", \
                g.created_at AS \"created_at!: i64\", \
                g.updated_at AS \"updated_at!: i64\" \
             FROM genres g \
             JOIN media_item_genres mig ON mig.genre_id = g.id \
             WHERE mig.media_item_id = ?1 \
             ORDER BY g.name",
        media_item_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Genres across a show's episodes, deduped — the write path attaches a show's
/// genres to each matched episode, so the rollup reads distinct ids.
pub async fn find_genres_for_show(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<Genre>, ModelError> {
    sqlx::query_as!(
        Genre,
        "SELECT DISTINCT g.id AS \"id!: GenreId\", \
                g.key AS \"key!: String\", \
                g.name AS \"name!: String\", \
                g.created_at AS \"created_at!: i64\", \
                g.updated_at AS \"updated_at!: i64\" \
             FROM genres g \
             JOIN media_item_genres mig ON mig.genre_id = g.id \
             JOIN media_items mi ON mi.id = mig.media_item_id \
             WHERE mi.season_id IN (SELECT id FROM tv_seasons WHERE show_id = ?1) \
             ORDER BY g.name",
        show_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Genres across one season's episodes — the season-level counterpart of
/// [`find_genres_for_show`].
pub async fn find_genres_for_season(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Vec<Genre>, ModelError> {
    sqlx::query_as!(
        Genre,
        "SELECT DISTINCT g.id AS \"id!: GenreId\", \
                g.key AS \"key!: String\", \
                g.name AS \"name!: String\", \
                g.created_at AS \"created_at!: i64\", \
                g.updated_at AS \"updated_at!: i64\" \
             FROM genres g \
             JOIN media_item_genres mig ON mig.genre_id = g.id \
             JOIN media_items mi ON mi.id = mig.media_item_id \
             WHERE mi.season_id = ?1 \
             ORDER BY g.name",
        season_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Batch-fetch genres for many items in one query, keyed by item; a missing key
/// means the item has no genres.
pub async fn find_genres_for_items_batch(
    pool: &SqlitePool,
    media_item_ids: &[ItemId],
) -> Result<std::collections::HashMap<ItemId, Vec<Genre>>, ModelError> {
    if media_item_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    use sqlx::QueryBuilder;

    let mut builder = QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT mig.media_item_id, g.id, g.key, g.name, g.created_at, g.updated_at \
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
        key: String,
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
            key: row.key,
            name: row.name,
            created_at: row.created_at,
            updated_at: row.updated_at,
        });
    }

    Ok(map)
}

/// Item ids tagged with a genre, ordered by id — UUIDs, so deterministic but
/// arbitrary, which is all pagination needs.
///
/// Returns empty for a genre with no tags and for a missing genre id; callers
/// validate the id separately and use [`count_items_by_genre`] for the total.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_item_ids_by_genre(
    pool: &SqlitePool,
    params: &FindItemsByGenreParams,
) -> Result<Vec<ItemId>, ModelError> {
    let rows = sqlx::query_scalar!(
        "SELECT media_item_id AS \"media_item_id!: ItemId\" FROM media_item_genres \
             WHERE genre_id = ?1 ORDER BY media_item_id \
             LIMIT ?2 OFFSET ?3",
        &params.genre_id,
        params.limit,
        params.offset
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows)
}

/// Raw count of `media_item_genres` rows for a genre, episodes included, with
/// `restriction` excluding over-ceiling items.
///
/// The UI's browse counts come from `media_item::count_genre_matches` +
/// `count_genre_shows` instead, which collapse episodes so one show cannot
/// inflate the number; this raw total is only for internal callers.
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

/// Delete a genre; its tags cascade via the FK. Idempotent.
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
