//! MediaItem repository — relations.

use super::*;

#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_season_id(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                    episode_number, album_id, track_number, created_at, updated_at \
             FROM media_items WHERE season_id = ?1 ORDER BY episode_number",
    )
    .bind(season_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all media items belonging to episodes across all seasons of a show.
///
/// Joins through `tv_seasons` to resolve the show → seasons → episodes
/// relationship. Ordered by season_number, then episode_number.
///
/// Only returns episodes that have been linked to a season — items with
/// `season_id = NULL` (unlinked files) are excluded.
///
/// Loads every episode for every season without pagination — fine for repository
/// callers but a production TV-browsing endpoint should use a paginated variant
/// (to be added when TV endpoints are built).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN tv_seasons ts ON ts.id = mi.season_id \
             WHERE ts.show_id = ?1 \
             ORDER BY ts.season_number, mi.episode_number",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find every episode across all seasons of a set of shows.
///
/// Joins through `tv_seasons` to resolve show → seasons → episodes, ordered
/// by season number then episode number. Only episodes linked to a season
/// (`season_id` set) are returned. Used to hydrate the season → episode subtree
/// of every show in a browse page in one round-trip; the caller groups the
/// returned rows by `season_id`.
///
/// Returns an empty `Vec` when `show_ids` is empty — no query is executed.
pub async fn find_episodes_by_show_ids(
    pool: &SqlitePool,
    show_ids: &[ShowId],
) -> Result<Vec<MediaItem>, ModelError> {
    if show_ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN tv_seasons ts ON ts.id = mi.season_id \
             WHERE ts.show_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in show_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(") ORDER BY ts.season_number, mi.episode_number");

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
/// filename-title fallback (`provider = 'fallback'`), or a review flag. Used
/// by the admin "enrich this show" flow, which enqueues every incomplete
/// episode of a show through the enrichment pool. Scoped via `tv_seasons`, so
/// only present episodes of the given show are considered. Mirrors
/// [`find_enrichable_by_library_id`](Self::find_enrichable_by_library_id) but
/// adds `needs_review` so an admin re-enrich also retries flagged episodes.
/// Find a show's present episodes that still need enrichment: no metadata
/// row, a bare fallback title, or a `needs_review` flag. Used by tests (the
/// admin show flow now enqueues a single Show task, so the production caller
/// is gone).
// Used by tests via the test-utils feature.
/// Find all media items (episodes) belonging to a season, paginated and
/// ordered by episode number — the TV-browsing variant of
/// [`find_by_season_id`]. `restriction` optionally filters by content rating.
pub async fn find_by_season_id_paginated(
    pool: &SqlitePool,
    params: &FindBySeasonIdPaginated,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE mi.season_id = ");
    builder.push_bind(params.season_id.clone());
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY mi.episode_number LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count episodes linked to a season.
/// `restriction` optionally filters by content rating.
pub async fn count_by_season_id(
    pool: &SqlitePool,
    season_id: SeasonId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM media_items mi");
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE mi.season_id = ");
    builder.push_bind(season_id);
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Find all episodes across every season of a show, paginated and ordered by
/// season number then episode number — the TV-browsing variant of
/// [`find_by_show_id`]. `restriction` optionally filters by content rating.
pub async fn find_by_show_id_paginated(
    pool: &SqlitePool,
    params: &FindByShowIdPaginated,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN tv_seasons ts ON ts.id = mi.season_id",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE ts.show_id = ");
    builder.push_bind(params.show_id.clone());
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY ts.season_number, mi.episode_number LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count episodes across every season of a show.
/// `restriction` optionally filters by content rating.
pub async fn count_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN tv_seasons ts ON ts.id = mi.season_id",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE ts.show_id = ");
    builder.push_bind(show_id);
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Find all tracks of an album, paginated and ordered by track number — the
/// music-browsing surface. `restriction` optionally filters by content rating
/// (music ratings are always NULL, so this is a no-op for music in practice).
pub async fn find_by_album_id_paginated(
    pool: &SqlitePool,
    params: &FindByAlbumIdPaginated,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE mi.album_id = ");
    builder.push_bind(params.album_id.clone());
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY mi.track_number LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count tracks in an album.
/// `restriction` optionally filters by content rating. `allowed` restricts to
/// the viewer's granted libraries.
pub async fn count_by_album_id(
    pool: &SqlitePool,
    album_id: AlbumId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM media_items mi");
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE mi.album_id = ");
    builder.push_bind(album_id);
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Find all tracks by an artist (across albums), paginated and ordered by
/// album then track number — the music-browsing surface.
/// `restriction` optionally filters by content rating.
pub async fn find_by_artist_id_paginated(
    pool: &SqlitePool,
    params: &FindByArtistIdPaginated,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN albums a ON a.id = mi.album_id",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE a.artist_id = ");
    builder.push_bind(params.artist_id.clone());
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY a.title, mi.track_number LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count all tracks by an artist (across albums).
/// `restriction` optionally filters by content rating. `allowed` restricts to
/// the viewer's granted libraries.
pub async fn count_by_artist_id(
    pool: &SqlitePool,
    artist_id: ArtistId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN albums a ON a.id = mi.album_id",
    );
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE a.artist_id = ");
    builder.push_bind(artist_id);
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}
