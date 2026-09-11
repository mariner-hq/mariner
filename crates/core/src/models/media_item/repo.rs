use super::model::{
    FindByAlbumIdPaginated, FindByArtistIdPaginated, FindBySeasonIdPaginated,
    FindByShowIdPaginated, FindPaginated, MediaItem, MediaItemWithLibrary, NewMediaItem,
    NextEpisodeParams, ScanPreload, SearchByTitle, UpdateMediaItem, UpdateSizeMtime,
};
use crate::domain::{AlbumId, ArtistId, GenreId, ItemId, LibraryId, PersonId, SeasonId, ShowId};
use crate::models::error::ModelError;
use crate::models::media_metadata::{
    push_content_rating_filter, push_content_rating_filter_on, push_content_rating_join,
};
use crate::parental::ContentRestriction;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WriteCommand, WritePriority};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use tokio::sync::oneshot;

/// Insert a new media item and return the full row with its generated id.
// Used by the api crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn insert(
    write_actor: &WriteActorHandle,
    new: &NewMediaItem,
) -> Result<MediaItem, ModelError> {
    let id = ItemId::new();

    write_actor
        .insert(
            WritePriority::Low,
            TableName::MediaItems,
            vec![
                "id",
                "library_id",
                "path",
                "size",
                "mtime",
                "created_at",
                "updated_at",
                "season_id",
                "episode_number",
                "album_id",
                "track_number",
            ],
            vec![
                SqlValue::text(id.to_string()),
                SqlValue::text(new.library_id().to_string()),
                SqlValue::text(new.path()),
                SqlValue::integer(new.size()),
                SqlValue::integer(new.mtime()),
                SqlValue::integer(new.created_at()),
                SqlValue::integer(new.updated_at()),
                SqlValue::opt_text(new.season_id().map(|s| s.to_string())),
                SqlValue::opt_integer(new.episode_number()),
                SqlValue::opt_text(new.album_id().map(|s| s.to_string())),
                SqlValue::opt_integer(new.track_number()),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(MediaItem {
        id,
        library_id: new.library_id(),
        path: new.path().to_owned(),
        size: new.size(),
        mtime: new.mtime(),
        missing_since: None,
        season_id: new.season_id(),
        episode_number: new.episode_number(),
        album_id: new.album_id(),
        track_number: new.track_number(),
        created_at: new.created_at(),
        updated_at: new.updated_at(),
    })
}

/// Find a media item by its id.
pub async fn find_by_id(pool: &SqlitePool, id: ItemId) -> Result<MediaItem, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                    episode_number, album_id, track_number, created_at, updated_at \
             FROM media_items WHERE id = ?1",
    )
    .bind(id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// The two content ratings that decide whether one item may be served: the
/// item's own and, for an episode, its show's. Series are rated at the show
/// level, so an item-only check never blocks a restricted show's episodes.
/// `show_rating` is NULL for movies, music and orphaned episodes.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct RestrictionRatings {
    pub item_rating: Option<String>,
    pub show_rating: Option<String>,
}

/// The rating pair for one item, or `None` when the item does not exist.
pub async fn find_restriction_ratings(
    pool: &SqlitePool,
    id: ItemId,
) -> Result<Option<RestrictionRatings>, ModelError> {
    sqlx::query_as::<_, RestrictionRatings>(
        "SELECT mm.content_rating AS item_rating, ts_show.content_rating AS show_rating \
         FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         LEFT JOIN tv_seasons ts ON ts.id = mi.season_id \
         LEFT JOIN tv_shows ts_show ON ts_show.id = ts.show_id \
         WHERE mi.id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Return the library a media item belongs to — a single-column lookup for
/// scope checks that do not need the full row.
/// Returns `MediaItemNotFound` when the item does not exist.
pub async fn find_library_id(pool: &SqlitePool, id: ItemId) -> Result<LibraryId, ModelError> {
    sqlx::query_as::<_, (LibraryId,)>("SELECT library_id FROM media_items WHERE id = ?1")
        .bind(id.clone())
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?
        .map(|(library_id,)| library_id)
        .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// Find the season a media item belongs to — `None` for movies/music (no
/// season).
pub async fn find_season_id(pool: &SqlitePool, id: ItemId) -> Result<Option<SeasonId>, ModelError> {
    sqlx::query_as::<_, (Option<SeasonId>,)>("SELECT season_id FROM media_items WHERE id = ?1")
        .bind(id.clone())
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?
        .map(|(season_id,)| season_id)
        .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// Find a media item by its path and library id (used after insert to retrieve the row).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_path_and_library(
    pool: &SqlitePool,
    path: &str,
    library_id: LibraryId,
) -> Result<MediaItem, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                    episode_number, album_id, track_number, created_at, updated_at \
             FROM media_items WHERE path = ?1 AND library_id = ?2",
    )
    .bind(path)
    .bind(library_id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(format!("{path} in library {library_id}")))
}

/// Preload scan-relevant data (id, size, mtime, missing_since) for every
/// media item in a library, keyed by path. Used by the scanner to avoid
/// per-file DB lookups.
pub async fn find_scan_preload_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<ScanPreload>, ModelError> {
    sqlx::query_as::<_, (ItemId, String, i64, i64, Option<i64>)>(
        "SELECT id, path, size, mtime, missing_since FROM media_items WHERE library_id = ?1",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
    .map(|rows| {
        rows.into_iter()
            .map(|(id, path, size, mtime, missing_since)| ScanPreload {
                id,
                path,
                size,
                mtime,
                missing_since,
            })
            .collect()
    })
}

/// Find all media items belonging to a library, ordered by path.
///
/// **Warning:** Loads every row without limit — prefer
/// [`find_by_library_id_paginated`] for production callers.
// Used by the api crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                    episode_number, album_id, track_number, created_at, updated_at \
             FROM media_items WHERE library_id = ?1 ORDER BY path",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find media items in a library with offset/limit pagination, ordered by path.
///
/// `restriction` optionally excludes items whose content rating
/// exceeds the user's maximum; `None` lists everything.
pub async fn find_by_library_id_paginated(
    pool: &SqlitePool,
    params: &FindPaginated,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, mi.missing_since, \
                    mi.season_id, mi.episode_number, mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi",
    );

    // Join media_metadata when needed for sort or content-rating filter.
    // Both paths use the same alias `mm` — add it once.
    let needs_mm = matches!(
        params.sort,
        super::model::LibraryItemSort::Title | super::model::LibraryItemSort::Year
    ) || restriction.is_some();
    if needs_mm {
        builder.push(" LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id");
    }

    builder.push(" WHERE mi.library_id = ");
    builder.push_bind(params.library_id.clone());
    push_content_rating_filter(&mut builder, restriction);
    match params.sort {
        super::model::LibraryItemSort::Added => {
            builder.push(" ORDER BY mi.created_at DESC, mi.id DESC ");
        }
        super::model::LibraryItemSort::Title => {
            builder.push(" ORDER BY mm.title ASC NULLS LAST, mi.id ");
        }
        super::model::LibraryItemSort::Year => {
            builder.push(" ORDER BY mm.year DESC NULLS LAST, mi.id ");
        }
    }
    builder.push("LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count media items in a library.
///
/// `restriction` optionally excludes items whose content rating
/// exceeds the user's maximum, mirroring [`find_by_library_id_paginated`].
pub async fn count_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM media_items mi");
    push_content_rating_join(&mut builder, restriction, "mi.id");
    builder.push(" WHERE mi.library_id = ");
    builder.push_bind(library_id);
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Batch-count media items per library — one query instead of N.
///
/// Returns a map from library_id → count. Libraries with zero items are
/// omitted from the result.
pub async fn counts_by_library_ids(
    pool: &SqlitePool,
    library_ids: &[LibraryId],
) -> Result<std::collections::HashMap<LibraryId, i64>, ModelError> {
    if library_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let mut builder = sqlx::QueryBuilder::new(
        "SELECT library_id, COUNT(*) FROM media_items WHERE library_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in library_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(") GROUP BY library_id");

    let rows: Vec<(LibraryId, i64)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().collect())
}

/// Count media items currently present on disk (`missing_since IS NULL`).
///
/// Global admin/system count — no content-rating filter (the admin sees
/// everything).
pub async fn count_present(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM media_items WHERE missing_since IS NULL")
            .fetch_one(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Count media items currently missing from disk (`missing_since IS NOT NULL`).
pub async fn count_missing(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM media_items WHERE missing_since IS NOT NULL")
            .fetch_one(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Sum of `size` across present media items (bytes).
///
/// `NULL`-safe: an empty table sums to 0, not NULL.
pub async fn sum_present_size(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COALESCE(SUM(size), 0) FROM media_items WHERE missing_since IS NULL",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Per-library present-item count, present bytes, and missing count.
///
/// Returns a map library_id → (present_count, present_bytes, missing_count).
/// Libraries with no items at all are omitted. Drives the admin Storage page.
pub async fn size_by_library(
    pool: &SqlitePool,
) -> Result<std::collections::HashMap<LibraryId, (i64, i64, i64)>, ModelError> {
    let rows: Vec<(LibraryId, i64, i64, i64)> = sqlx::query_as(
        "SELECT library_id,\n\
                SUM(CASE WHEN missing_since IS NULL THEN 1 ELSE 0 END) AS present_count,\n\
                COALESCE(SUM(CASE WHEN missing_since IS NULL THEN size ELSE 0 END), 0) AS present_bytes,\n\
                SUM(CASE WHEN missing_since IS NOT NULL THEN 1 ELSE 0 END) AS missing_count\n\
         FROM media_items GROUP BY library_id",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|(id, present_count, present_bytes, missing_count)| {
            (id, (present_count, present_bytes, missing_count))
        })
        .collect())
}

/// Search non-episode media items by title or person-name substring,
/// optionally filtered by library type.
///
/// Push a MAR-033 grant filter for the given table alias:
/// `AND {alias}.library_id IN (…)`. Pushes nothing for `None` (admins) and
/// `AND {alias}.library_id IN (SELECT 1 WHERE 0)` for an empty grant set (a
/// standard user with no grants sees nothing).
///
/// Shared by every cross-library content query (search/genre/person) so the
/// grant filter is applied once, consistently.
pub(crate) fn push_library_filter(
    builder: &mut QueryBuilder<Sqlite>,
    allowed: Option<&[LibraryId]>,
    alias: &str,
) {
    let Some(ids) = allowed else { return };
    builder.push(" AND ");
    builder.push(alias);
    builder.push(".library_id IN (");
    push_id_list(builder, ids);
    builder.push(")");
}

/// Push `?, ?, …` (or `SELECT 1 WHERE 0` for the empty set) — the id-list
/// body shared by [`push_library_filter`] and [`push_show_library_filter`].
pub(crate) fn push_id_list(builder: &mut QueryBuilder<Sqlite>, ids: &[LibraryId]) {
    if ids.is_empty() {
        builder.push("SELECT 1 WHERE 0");
        return;
    }
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            builder.push(", ");
        }
        builder.push_bind(id.to_string());
    }
}

/// Push a MAR-033 grant filter for a TV-show query: `AND ts.library_id IN (…)`
/// — `tv_shows` carries its `library_id` directly, so a show is visible when
/// its own library is granted.
pub(crate) fn push_show_library_filter(
    builder: &mut QueryBuilder<Sqlite>,
    allowed: Option<&[LibraryId]>,
) {
    let Some(ids) = allowed else { return };
    builder.push(" AND ts.library_id IN (");
    push_id_list(builder, ids);
    builder.push(")");
}

/// Matches the effective metadata title (not the raw filename) **or** any
/// cast/crew member whose name contains the query. Episodes are excluded —
/// TV search results surface as shows (see [`search_matches`]). Uses simple
/// `LIKE '%query%'` matching — not FTS5 (deferred to a future task).
/// `restriction` optionally filters by content rating. `allowed` restricts to
/// the viewer's granted libraries (MAR-033) — `None` (admins) is unrestricted.
///
/// Items-only legacy path: production search runs the union in
/// [`search_matches`] (items + shows); this fn is kept as the items-branch
/// spec mirror, covered by its unit tests only.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn search_by_title(
    pool: &SqlitePool,
    params: &SearchByTitle<'_>,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN media_metadata mm ON mm.media_item_id = mi.id \
             JOIN libraries l ON l.id = mi.library_id \
             WHERE mi.season_id IS NULL AND (mm.title LIKE '%' || ",
    );
    builder.push_bind(params.query);
    builder.push(
        " || '%' OR EXISTS (SELECT 1 FROM media_item_cast mic \
              JOIN people p ON p.id = mic.person_id \
              WHERE mic.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(params.query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM media_item_crew micr \
              JOIN people p ON p.id = micr.person_id \
              WHERE micr.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(params.query);
    builder.push(" || '%')) AND (");
    builder.push_bind(params.media_type);
    builder.push(" IS NULL OR l.type = ");
    builder.push_bind(params.media_type);
    builder.push(")");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
    builder.push(" ORDER BY mm.title LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count non-episode media items matching a title or person-name search,
/// optionally filtered by library type. `allowed` restricts to the viewer's
/// granted libraries (MAR-033).
pub async fn count_search_by_title(
    pool: &SqlitePool,
    query: &str,
    media_type: Option<&str>,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) \
             FROM media_items mi \
             JOIN media_metadata mm ON mm.media_item_id = mi.id \
             JOIN libraries l ON l.id = mi.library_id \
             WHERE mi.season_id IS NULL AND (mm.title LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%' OR EXISTS (SELECT 1 FROM media_item_cast mic \
              JOIN people p ON p.id = mic.person_id \
              WHERE mic.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM media_item_crew micr \
              JOIN people p ON p.id = micr.person_id \
              WHERE micr.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(" || '%')) AND (");
    builder.push_bind(media_type);
    builder.push(" IS NULL OR l.type = ");
    builder.push_bind(media_type);
    builder.push(")");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// One unified search hit: which table the row came from and its id.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SearchMatch {
    pub result_kind: String,
    pub result_id: String,
}

/// One page of search matches across non-episode media items and TV shows,
/// ordered by title — the unified search results list.
///
/// Episodes are never returned directly: a TV hit surfaces as its show (the
/// show matches when its own title, or any episode's title/cast/crew, matches
/// the query). The `type` filter applies to each branch (`movie`/`music` →
/// items, `tv` → shows, omitted → both). `restriction` filters each branch on
/// its own rating column (`mm.content_rating` for items, `ts.content_rating`
/// for shows).
///
/// The items branch's WHERE must stay identical to [`count_search_by_title`]
/// and the shows branch's to `tv_show::count_search_shows` — the totals they
/// return drive this list's pagination. `allowed` restricts to the viewer's
/// granted libraries (MAR-033) — `None` (admins) is unrestricted.
pub async fn search_matches(
    pool: &SqlitePool,
    query: &str,
    media_type: Option<&str>,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
    offset: i64,
    limit: i64,
) -> Result<Vec<SearchMatch>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT 'item' AS result_kind, mi.id AS result_id, mm.title AS sort_title \
         FROM media_items mi \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE mi.season_id IS NULL AND (mm.title LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%' OR EXISTS (SELECT 1 FROM media_item_cast mic \
              JOIN people p ON p.id = mic.person_id \
              WHERE mic.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM media_item_crew micr \
              JOIN people p ON p.id = micr.person_id \
              WHERE micr.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(" || '%')) AND (");
    builder.push_bind(media_type);
    builder.push(" IS NULL OR l.type = ");
    builder.push_bind(media_type);
    builder.push(")");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
    builder.push(
        " UNION ALL \
         SELECT 'show' AS result_kind, ts.id AS result_id, ts.title AS sort_title \
         FROM tv_shows ts \
         WHERE (ts.title LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%' OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_metadata mm ON mm.media_item_id = mi.id \
              WHERE tvs.show_id = ts.id AND mm.title LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_cast mic ON mic.media_item_id = mi.id \
              JOIN people p ON p.id = mic.person_id \
              WHERE tvs.show_id = ts.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_crew micr ON micr.media_item_id = mi.id \
              JOIN people p ON p.id = micr.person_id \
              WHERE tvs.show_id = ts.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(" || '%')) AND (");
    builder.push_bind(media_type);
    builder.push(" IS NULL OR ");
    builder.push_bind(media_type);
    builder.push(" = 'tv')");
    push_show_library_filter(&mut builder, allowed);
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");
    builder.push(" ORDER BY sort_title, result_kind, result_id LIMIT ");
    builder.push_bind(limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);

    builder
        .build_query_as::<SearchMatch>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// One page of genre matches across non-episode media items and TV shows,
/// ordered by title — the genre-items list.
///
/// Episodes are never returned directly: a TV hit surfaces as its show (the
/// show matches when any of its episodes carries the genre tag). The items
/// branch covers movies/music tagged with the genre; the shows branch covers
/// shows with a genre-tagged episode. `restriction` filters each branch on its
/// own rating column (`mm.content_rating` for items, `ts.content_rating` for
/// shows).
///
/// The items branch's WHERE must stay identical to [`count_genre_matches`]
/// and the shows branch's to [`count_genre_shows`] — the totals they return
/// drive this list's pagination. `allowed` restricts to the viewer's granted
/// libraries (MAR-033).
pub async fn genre_matches(
    pool: &SqlitePool,
    genre_id: GenreId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
    offset: i64,
    limit: i64,
) -> Result<Vec<SearchMatch>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT 'item' AS result_kind, mi.id AS result_id, mm.title AS sort_title \
         FROM media_items mi \
         JOIN media_item_genres mig ON mig.media_item_id = mi.id \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mig.genre_id = ",
    );
    builder.push_bind(genre_id.clone());
    builder.push(" AND mi.season_id IS NULL");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
    builder.push(
        " UNION ALL \
         SELECT 'show' AS result_kind, ts.id AS result_id, ts.title AS sort_title \
         FROM tv_shows ts \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_genres mig ON mig.media_item_id = mi.id \
              WHERE tvs.show_id = ts.id AND mig.genre_id = ",
    );
    builder.push_bind(genre_id);
    builder.push(")");
    push_show_library_filter(&mut builder, allowed);
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");
    builder.push(" ORDER BY sort_title, result_kind, result_id LIMIT ");
    builder.push_bind(limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);

    builder
        .build_query_as::<SearchMatch>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count non-episode media items tagged with a genre — the items-branch total
/// for [`genre_matches`].
///
/// The WHERE clause must stay identical to the items branch of
/// `genre_matches` — this count drives its pagination. `allowed` restricts to
/// the viewer's granted libraries (MAR-033).
pub async fn count_genre_matches(
    pool: &SqlitePool,
    genre_id: GenreId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN media_item_genres mig ON mig.media_item_id = mi.id \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mig.genre_id = ",
    );
    builder.push_bind(genre_id);
    builder.push(" AND mi.season_id IS NULL");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Count TV shows with at least one genre-tagged episode — the shows-branch
/// total for [`genre_matches`].
///
/// The WHERE clause must stay identical to the shows branch of
/// `genre_matches` — this count drives its pagination. `allowed` restricts to
/// the viewer's granted libraries (MAR-033).
pub async fn count_genre_shows(
    pool: &SqlitePool,
    genre_id: GenreId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM tv_shows ts \
         WHERE EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_genres mig ON mig.media_item_id = mi.id \
              WHERE tvs.show_id = ts.id AND mig.genre_id = ",
    );
    builder.push_bind(genre_id);
    builder.push(")");
    push_show_library_filter(&mut builder, allowed);
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Count the **browse entries** tagged with each genre — the number a genre
/// card/header should show: one per movie/music item, plus one per distinct TV
/// show (episodes never inflate it).
///
/// A show counts once regardless of how many of its episodes carry the genre
/// tag, so "30 Drama episodes" reads as "1 Drama show". Returns an empty map
/// when `genre_ids` is empty — no query is executed.
pub async fn count_genre_browse_entries_batch(
    pool: &SqlitePool,
    genre_ids: &[GenreId],
) -> Result<std::collections::HashMap<GenreId, i64>, ModelError> {
    if genre_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    // Two-branch count (L7): the item branch counts one row per movie/music
    // item (`season_id IS NULL`); the show branch counts one per DISTINCT show
    // (episodes collapse via `COUNT(DISTINCT ts.show_id)`). Both branches
    // filter `genre_id` through `idx_media_item_genres_genre_id` — no
    // per-row string keys and no `COUNT(DISTINCT)` over a synthetic key.
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT genre_id, SUM(cnt) AS \"count\" FROM ( \
             SELECT mig.genre_id, COUNT(*) AS cnt \
             FROM media_item_genres mig \
             JOIN media_items mi ON mi.id = mig.media_item_id \
             WHERE mi.season_id IS NULL AND mig.genre_id IN (",
    );
    push_genre_ids(&mut builder, genre_ids);
    builder.push(
        ") GROUP BY mig.genre_id \
         UNION ALL \
         SELECT mig.genre_id, COUNT(DISTINCT ts.show_id) AS cnt \
         FROM media_item_genres mig \
         JOIN media_items mi ON mi.id = mig.media_item_id \
         JOIN tv_seasons ts ON ts.id = mi.season_id \
         WHERE mig.genre_id IN (",
    );
    push_genre_ids(&mut builder, genre_ids);
    builder.push(") GROUP BY mig.genre_id) GROUP BY genre_id");

    #[derive(sqlx::FromRow)]
    struct Row {
        genre_id: GenreId,
        count: i64,
    }

    let rows: Vec<Row> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|r| (r.genre_id, r.count)).collect())
}

/// Push a `?`-parameterized IN-list of genre ids into a query builder.
fn push_genre_ids(builder: &mut QueryBuilder<Sqlite>, genre_ids: &[GenreId]) {
    let mut separated = builder.separated(", ");
    for id in genre_ids {
        separated.push_bind(id);
    }
}

/// Push a `?`-parameterized IN-list of allowed rating strings.
fn push_allowed_ratings(builder: &mut QueryBuilder<Sqlite>, restriction: &ContentRestriction) {
    let mut separated = builder.separated(", ");
    for rating in restriction.allowed_ratings {
        separated.push_bind(*rating);
    }
}

/// Count the browse entries tagged with a single genre — see
/// [`count_genre_browse_entries_batch`].
///
/// `restriction` filters items on `mm.content_rating` and shows on
/// `ts.content_rating`, mirroring the genre-items listing, so a restricted
/// user sees the same count on the genre detail card as the list it heads.
pub async fn count_genre_browse_entries(
    pool: &SqlitePool,
    genre_id: GenreId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    // Two-branch count (L7), mirroring `count_genre_browse_entries_batch`:
    // one per movie/music item, plus one per distinct TV show. `restriction`
    // filters each branch on its own rating column, mirroring `genre_matches`
    // exactly so the detail count matches the genre-items list it heads: the
    // item branch (movies/music, `season_id IS NULL`) filters its own
    // `media_metadata.content_rating`; the show branch filters the show's
    // `show.content_rating`. A show is hidden only when ITS rating is above the
    // max, never because a single genre-tagged episode carries a harsher
    // rating (the list shows the whole show).
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT SUM(cnt) FROM ( \
             SELECT COUNT(*) AS cnt \
             FROM media_item_genres mig \
             JOIN media_items mi ON mi.id = mig.media_item_id \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE mig.genre_id = ",
    );
    builder.push_bind(genre_id.clone());
    builder.push(" AND mi.season_id IS NULL");
    if let Some(restriction) = restriction {
        builder.push(" AND (mm.content_rating IS NULL OR UPPER(mm.content_rating) IN (");
        push_allowed_ratings(&mut builder, restriction);
        builder.push("))");
    }
    builder.push(
        " UNION ALL \
         SELECT COUNT(DISTINCT ts.show_id) AS cnt \
         FROM media_item_genres mig \
         JOIN media_items mi ON mi.id = mig.media_item_id \
         JOIN tv_seasons ts ON ts.id = mi.season_id \
         JOIN tv_shows show ON show.id = ts.show_id \
         WHERE mig.genre_id = ",
    );
    builder.push_bind(genre_id);
    if let Some(restriction) = restriction {
        builder.push(" AND (show.content_rating IS NULL OR UPPER(show.content_rating) IN (");
        push_allowed_ratings(&mut builder, restriction);
        builder.push("))");
    }
    builder.push(")");

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// shows, ordered by title — the person-credits list.
///
/// Episodes are never returned directly: a TV hit surfaces as its show (the
/// show matches when the person is credited — cast or crew — on any of its
/// episodes). The items branch covers movies/music the person is credited on
/// directly; the shows branch covers shows whose episodes carry the credit.
/// `restriction` filters each branch on its own rating column
/// (`mm.content_rating` for items, `ts.content_rating` for shows).
///
/// The items branch's WHERE must stay identical to [`count_person_matches`]
/// and the shows branch's to [`count_person_shows`] — the totals they return
/// drive this list's pagination. `allowed` restricts to the viewer's granted
/// libraries (MAR-033).
pub async fn person_matches(
    pool: &SqlitePool,
    person_id: PersonId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
    offset: i64,
    limit: i64,
) -> Result<Vec<SearchMatch>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT 'item' AS result_kind, mi.id AS result_id, mm.title AS sort_title \
         FROM media_items mi \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.season_id IS NULL AND mi.id IN ( \
             SELECT media_item_id FROM media_item_cast WHERE person_id = ",
    );
    builder.push_bind(person_id.clone());
    builder.push(
        " UNION \
             SELECT media_item_id FROM media_item_crew WHERE person_id = ",
    );
    builder.push_bind(person_id.clone());
    builder.push(")");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
    builder.push(
        " UNION ALL \
         SELECT 'show' AS result_kind, ts.id AS result_id, ts.title AS sort_title \
         FROM tv_shows ts \
         WHERE (EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_cast mic ON mic.media_item_id = mi.id \
              WHERE tvs.show_id = ts.id AND mic.person_id = ",
    );
    builder.push_bind(person_id.clone());
    builder.push(
        ") OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_crew micr ON micr.media_item_id = mi.id \
              WHERE tvs.show_id = ts.id AND micr.person_id = ",
    );
    builder.push_bind(person_id);
    builder.push("))");
    push_show_library_filter(&mut builder, allowed);
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");
    builder.push(" ORDER BY sort_title, result_kind, result_id LIMIT ");
    builder.push_bind(limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);

    builder
        .build_query_as::<SearchMatch>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count non-episode media items a person is credited in (cast or crew) — the
/// items-branch total for [`person_matches`]. `allowed` restricts to the
/// viewer's granted libraries (MAR-033).
///
/// The WHERE clause must stay identical to the items branch of
/// `person_matches` — this count drives its pagination. `allowed` restricts to
/// the viewer's granted libraries (MAR-033).
pub async fn count_person_matches(
    pool: &SqlitePool,
    person_id: PersonId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.season_id IS NULL AND mi.id IN ( \
             SELECT media_item_id FROM media_item_cast WHERE person_id = ",
    );
    builder.push_bind(person_id.clone());
    builder.push(
        " UNION \
             SELECT media_item_id FROM media_item_crew WHERE person_id = ",
    );
    builder.push_bind(person_id);
    builder.push(")");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Count TV shows the person is credited on (cast or crew, via episodes) — the
/// shows-branch total for [`person_matches`].
///
/// The WHERE clause must stay identical to the shows branch of
/// `person_matches` — this count drives its pagination. `allowed` restricts to
/// the viewer's granted libraries (MAR-033).
pub async fn count_person_shows(
    pool: &SqlitePool,
    person_id: PersonId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM tv_shows ts \
         WHERE (EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_cast mic ON mic.media_item_id = mi.id \
              WHERE tvs.show_id = ts.id AND mic.person_id = ",
    );
    builder.push_bind(person_id.clone());
    builder.push(
        ") OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_crew micr ON micr.media_item_id = mi.id \
              WHERE tvs.show_id = ts.id AND micr.person_id = ",
    );
    builder.push_bind(person_id);
    builder.push("))");
    push_show_library_filter(&mut builder, allowed);
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Find items in a library that need enrichment: no metadata row, or a bare
/// filename-title fallback (`provider = 'fallback'`) that is still awaiting a
/// real provider match. A fallback item is deliberately re-enqueued when its
/// file changes (`_since`), and on full catch-up passes, so a failed item is
/// never left as a bare id forever. Pushes the filter into SQL with a LEFT
/// JOIN so large libraries (50k+ items) don't materialise in memory.
pub async fn find_enrichable_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE mi.library_id = ?1 \
               AND mi.missing_since IS NULL \
               AND (mm.media_item_id IS NULL OR mm.provider = 'fallback')",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find items that need enrichment **and were new or changed since `since`**
/// (a scan start time). The scanner stamps `created_at` on insert and
/// `updated_at` on size/mtime updates, so `since = scan start` selects exactly
/// the items touched by this scan. Used by the orchestrator's change-aware
/// enqueue: after a completed enrichment run, an unchanged re-scan enqueues
/// nothing — permanent failures are no longer replayed on every scan.
///
/// See docs/plans/scan-pipeline-status.md Step 7.
pub async fn find_enrichable_by_library_id_since(
    pool: &SqlitePool,
    library_id: LibraryId,
    since: i64,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE mi.library_id = ?1 \
               AND mi.missing_since IS NULL \
               AND (mm.media_item_id IS NULL OR mm.provider = 'fallback') \
               AND (mi.created_at >= ?2 OR mi.updated_at >= ?2)",
    )
    .bind(library_id)
    .bind(since)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find media items in a library that need technical probing — items with no
/// `media_technical_info` row, or whose file mtime changed since they were last
/// probed. Mirrors `find_enrichable_by_library_id` for the probe pool: the
/// orchestrator enqueues only these items instead of every item, so a no-op
/// rescan does no per-item freshness reads.
pub async fn find_probe_needing_by_library_id(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi \
             LEFT JOIN media_technical_info ti ON ti.media_item_id = mi.id \
             WHERE mi.library_id = ?1 \
               AND mi.missing_since IS NULL \
               AND (ti.media_item_id IS NULL OR ti.updated_at < mi.mtime)",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Season ids of a TV library with at least one probed episode — the
/// marker-analysis candidate set for the admin sweep (the freshness
/// predicate itself lives in `MarkerAnalysisService`, D-10).
pub async fn find_season_ids_needing_analysis(
    pool: &SqlitePool,
    library_id: LibraryId,
) -> Result<Vec<SeasonId>, ModelError> {
    let rows = sqlx::query_as::<_, (SeasonId,)>(
        "SELECT mi.season_id \
             FROM media_items mi \
             JOIN media_technical_info ti ON ti.media_item_id = mi.id \
             WHERE mi.library_id = ?1 \
               AND mi.season_id IS NOT NULL \
               AND mi.missing_since IS NULL \
               AND ti.duration_seconds IS NOT NULL \
             GROUP BY mi.season_id",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|(season_id,)| season_id).collect())
}

/// Count items missing a fresh trickplay sprite — the manual "generate now"
/// sweep's target set. The DB is the queue: probed (current probe) with a
/// video stream (a sprite requires one — audio-only items like music can
/// never generate), present on disk, in a trickplay-enabled library, and
/// without a trickplay row for the current file mtime. No in-memory task
/// list to lose on restart.
pub async fn count_trickplay_pending(
    pool: &SqlitePool,
    library_id: Option<&LibraryId>,
) -> Result<i64, ModelError> {
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN media_technical_info ti ON ti.media_item_id = mi.id \
         LEFT JOIN trickplay_data td ON td.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE mi.missing_since IS NULL \
           AND l.trickplay_enabled = 1 \
           AND ti.video_codec IS NOT NULL \
           AND ti.updated_at >= mi.mtime \
           AND (td.media_item_id IS NULL OR td.source_mtime != mi.mtime)",
    );
    push_trickplay_library_scope(&mut builder, library_id);
    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Find (up to `limit`) items missing a fresh trickplay sprite — the manual
/// "generate now" sweep's work list. Same predicate as
/// [`count_trickplay_pending`], capped so the enqueue stays a bounded batch.
pub async fn find_trickplay_pending(
    pool: &SqlitePool,
    library_id: Option<&LibraryId>,
    limit: i64,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
         FROM media_items mi \
         JOIN media_technical_info ti ON ti.media_item_id = mi.id \
         LEFT JOIN trickplay_data td ON td.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE mi.missing_since IS NULL \
           AND l.trickplay_enabled = 1 \
           AND ti.video_codec IS NOT NULL \
           AND ti.updated_at >= mi.mtime \
           AND (td.media_item_id IS NULL OR td.source_mtime != mi.mtime)",
    );
    push_trickplay_library_scope(&mut builder, library_id);
    builder.push(" ORDER BY mi.path ");
    builder.push("LIMIT ");
    builder.push_bind(limit);
    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Append `AND mi.library_id = ?` when a library scope is given.
fn push_trickplay_library_scope(
    builder: &mut sqlx::QueryBuilder<sqlx::Sqlite>,
    library_id: Option<&LibraryId>,
) {
    if let Some(lid) = library_id {
        builder.push(" AND mi.library_id = ");
        builder.push_bind(lid);
    }
}

/// Find a media item with its library name and type via JOIN.
pub async fn find_with_library_by_id(
    pool: &SqlitePool,
    id: ItemId,
) -> Result<MediaItemWithLibrary, ModelError> {
    sqlx::query_as::<_, MediaItemWithLibrary>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at, \
                    l.name AS library_name, l.type AS library_type \
             FROM media_items mi \
             JOIN libraries l ON l.id = mi.library_id \
             WHERE mi.id = ?1",
    )
    .bind(id.clone())
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::MediaItemNotFound(id.to_string()))
}

/// Update only the size, mtime, and updated_at of a media item.
///
/// Used by the scanner when a file's size or mtime has changed.
/// Does **not** touch any other columns — in particular, it does not modify
/// `missing_since`, `season_id`, `episode_number`, or any metadata-related
/// data, so a re-encoded file's TV season link, provider match, and manual
/// overrides survive a routine mtime change.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn update_size_mtime(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    params: &UpdateSizeMtime,
) -> Result<MediaItem, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::MediaItems,
            vec!["size", "mtime", "updated_at"],
            vec![
                SqlValue::integer(params.size),
                SqlValue::integer(params.mtime),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![SqlValue::text(params.id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::MediaItemNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id.clone()).await
}

/// Set `missing_since` on a media item. Called by the scanner when a
/// previously-known file is no longer found on disk.
// Used by the api crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn mark_missing(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    id: ItemId,
    missing_since: i64,
) -> Result<MediaItem, ModelError> {
    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::MediaItems,
            vec!["missing_since", "updated_at"],
            vec![
                SqlValue::integer(missing_since),
                SqlValue::integer(missing_since),
            ],
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::MediaItemNotFound(id.to_string()));
    }

    find_by_id(pool, id).await
}

/// Update the size and mtime of a media item.
/// Returns the updated row on success, or `MediaItemNotFound` if no row matches.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn update(
    pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    params: &UpdateMediaItem,
) -> Result<MediaItem, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| ModelError::DatabaseError(format!("system clock error: {e}")))?
        .as_secs() as i64;

    let rows = write_actor
        .update(
            WritePriority::Low,
            TableName::MediaItems,
            vec!["size", "mtime", "updated_at"],
            vec![
                SqlValue::integer(params.size),
                SqlValue::integer(params.mtime),
                SqlValue::integer(now),
            ],
            vec!["id"],
            vec![SqlValue::text(params.id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows == 0 {
        return Err(ModelError::MediaItemNotFound(params.id.to_string()));
    }

    find_by_id(pool, params.id.clone()).await
}

/// Delete a media item by its id.
/// Returns `Ok(())` whether or not a matching row existed.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: ItemId) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::MediaItems,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(())
}

/// A group of duplicate media items: same probed duration and same file size.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct DuplicateGroup {
    pub size: i64,
    pub duration_seconds: f64,
    pub item_count: i64,
}

/// One member of a duplicate group.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct DuplicateItem {
    pub id: ItemId,
    pub title: Option<String>,
    pub path: String,
    pub library_name: String,
    pub size: i64,
}

/// Probable duplicate detection (v1): present, probed items grouped by
/// `(size, duration_seconds)` with more than one member. Unprobed items have
/// no duration and are excluded — the UI copy says so honestly. Capped at
/// `max_groups` groups / `max_items_per_group` members.
pub async fn find_duplicate_groups(
    pool: &SqlitePool,
    max_groups: i64,
    max_items_per_group: i64,
) -> Result<Vec<(DuplicateGroup, Vec<DuplicateItem>)>, ModelError> {
    // Every group's members in ONE query (no per-group round trips): the
    // window function caps each group at `max_items_per_group` in SQL so the
    // fetch stays bounded even when a group has hundreds of members. Group
    // order is item_count DESC, size DESC; members are ordered by library
    // then path inside each group.
    #[derive(Debug, sqlx::FromRow)]
    struct RankedDuplicateItem {
        id: ItemId,
        title: Option<String>,
        path: String,
        library_name: String,
        size: i64,
        duration_seconds: f64,
        item_count: i64,
    }
    let rows: Vec<RankedDuplicateItem> = sqlx::query_as::<_, RankedDuplicateItem>(
        "WITH dups(size, duration_seconds, item_count) AS (\
            SELECT mi.size, ti.duration_seconds, COUNT(*) \
            FROM media_items mi \
            JOIN media_technical_info ti ON ti.media_item_id = mi.id \
            WHERE mi.missing_since IS NULL AND ti.duration_seconds IS NOT NULL \
            GROUP BY mi.size, ti.duration_seconds \
            HAVING COUNT(*) > 1 \
            ORDER BY COUNT(*) DESC, mi.size DESC \
            LIMIT ?1 \
         ), ranked AS (\
            SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
                   l.name AS library_name, mi.size AS size, \
                   ti.duration_seconds AS duration_seconds, d.item_count, \
                   ROW_NUMBER() OVER (\
                     PARTITION BY mi.size, ti.duration_seconds \
                     ORDER BY l.name, mi.path \
                   ) AS rn \
            FROM media_items mi \
            JOIN media_technical_info ti ON ti.media_item_id = mi.id \
            LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
            JOIN libraries l ON l.id = mi.library_id \
            JOIN dups d ON d.size = mi.size AND d.duration_seconds = ti.duration_seconds \
            WHERE mi.missing_since IS NULL \
         ) \
         SELECT id, title, path, library_name, size, duration_seconds, item_count \
         FROM ranked WHERE rn <= ?2 \
         ORDER BY item_count DESC, size DESC, duration_seconds DESC, library_name, path",
    )
    .bind(max_groups)
    .bind(max_items_per_group)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    if rows.is_empty() {
        return Ok(Vec::new());
    }

    // Re-group the flat rows by (size, duration) — the ORDER BY keeps each
    // group contiguous. `item_count` on the first row of each group is the
    // group's true size (from the dups CTE), not the capped fetch.
    let mut result: Vec<(DuplicateGroup, Vec<DuplicateItem>)> = Vec::new();
    let mut current_key: Option<(i64, f64)> = None;
    let mut current_count = 0i64;
    let mut current_items: Vec<DuplicateItem> = Vec::new();
    for row in rows {
        let key = (row.size, row.duration_seconds);
        if current_key != Some(key) {
            if let Some((size, duration_seconds)) = current_key {
                result.push((
                    DuplicateGroup {
                        size,
                        duration_seconds,
                        item_count: current_count,
                    },
                    std::mem::take(&mut current_items),
                ));
            }
            current_key = Some(key);
            current_count = row.item_count;
        }
        current_items.push(DuplicateItem {
            id: row.id,
            title: row.title,
            path: row.path,
            library_name: row.library_name,
            size: row.size,
        });
    }
    if let Some((size, duration_seconds)) = current_key {
        result.push((
            DuplicateGroup {
                size,
                duration_seconds,
                item_count: current_count,
            },
            current_items,
        ));
    }
    Ok(result)
}

/// A health-check row: an item needing attention.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct HealthItem {
    pub id: ItemId,
    pub title: Option<String>,
    pub path: String,
    /// Whether the row is a music track (has an album) vs a movie — lets the
    /// manual-resolve dialog pick the right default provider for it.
    pub is_track: bool,
    /// Why the item is in its bucket — `needs_review` | `fallback` | `missing`.
    /// Populated by the needs-review (unified) queries only; other queries
    /// leave it at its default (`None`).
    #[sqlx(default)]
    pub reason: Option<String>,
}

/// Present items whose file disappeared from disk (`missing_since` set).
pub async fn find_missing(pool: &SqlitePool, limit: i64) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track \
         FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.missing_since IS NOT NULL \
         ORDER BY mi.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Non-episode items whose provider metadata was flagged `needs_review`. TV
/// episodes are excluded — they roll up into their show (see
/// [`crate::models::tv_show::find_needs_review_shows`]).
pub async fn find_needs_review(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track \
         FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         WHERE mm.needs_review = 1 AND mi.season_id IS NULL \
         ORDER BY mm.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Non-episode items currently stuck with a filename-title fallback row
/// (`provider = 'fallback'`) — enrichment failed and they were given a bare
/// title until a later successful enrich replaces it. The admin health page
/// surfaces these so an admin can manually re-match them. TV episodes are
/// excluded — they roll up into their show (see
/// [`crate::models::tv_show::find_fallback_shows`]).
pub async fn find_fallback_metadata(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track \
         FROM media_metadata mm \
         JOIN media_items mi ON mi.id = mm.media_item_id \
         WHERE mm.provider = 'fallback' AND mi.season_id IS NULL AND mm.needs_review = 0 \
         ORDER BY mm.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count present media items in movie-type libraries (the overview's "Movies"
/// tile). Movies are defined by their library type, not by row shape — music
/// items also have `season_id`/`album_id` NULL, so a shape-based query would
/// miscount them.
pub async fn count_movies(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE l.type = 'movie' AND mi.missing_since IS NULL",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Count present non-episode media items with **no** provider-metadata row —
/// the overview's "Missing metadata" tile and the health page's media-items
/// bucket. Unenriched items (the post-scan state) count as missing metadata.
/// TV episodes are excluded — they roll up into their show (see
/// [`crate::models::tv_show::count_missing_metadata`]).
pub async fn count_missing_metadata(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.missing_since IS NULL AND mm.id IS NULL AND mi.season_id IS NULL",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Present non-episode items with no provider-metadata row, newest first — the
/// health page's media-items bucket (capped like the other buckets). TV
/// episodes are excluded — they roll up into their show.
pub async fn find_missing_metadata(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, NULL AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track \
         FROM media_items mi \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE mi.missing_since IS NULL AND mm.id IS NULL AND mi.season_id IS NULL \
         ORDER BY mi.updated_at DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count present items in MOVIE-type libraries that still need a metadata
/// match — the unified needs-review union: flagged `needs_review`, stuck on a
/// filename-title fallback row, or never enriched (no metadata row at all).
/// Scoped by library type so TV-library standalone files (extras, unparseable)
/// never leak into the movie count — they roll up into their parent show.
pub async fn count_needs_review_movies(pool: &SqlitePool) -> Result<i64, ModelError> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE l.type = 'movie' AND mi.missing_since IS NULL \
           AND (mm.id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1)",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Present items in MOVIE-type libraries that still need a metadata match —
/// the unified needs-review list (see [`count_needs_review_movies`]).
/// Paginated; each row carries its bucket reason. Ordered newest first.
pub async fn find_needs_review_movies(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track, \
             CASE WHEN mm.needs_review = 1 THEN 'needs_review' \
                  WHEN mm.provider = 'fallback' THEN 'fallback' \
                  ELSE 'missing' END AS reason \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE l.type = 'movie' AND mi.missing_since IS NULL \
           AND (mm.id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1) \
         ORDER BY mi.updated_at DESC LIMIT ?1 OFFSET ?2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Standalone items (no season) in TV-type libraries still needing a metadata
/// match — the extras roll-up source. These are unparseable TV-library files
/// (DVD extras, one-offs) that must never render as individual needs-review
/// rows; the service attributes them to their parent show folder (path prefix)
/// and surfaces them as badges / an aggregated info line instead.
pub async fn find_tv_library_standalone_issues(
    pool: &SqlitePool,
) -> Result<Vec<HealthItem>, ModelError> {
    sqlx::query_as::<_, HealthItem>(
        "SELECT mi.id AS id, mm.title AS title, mi.path AS path, \
             CASE WHEN mi.album_id IS NOT NULL THEN 1 ELSE 0 END AS is_track, \
             CASE WHEN mm.needs_review = 1 THEN 'needs_review' \
                  WHEN mm.provider = 'fallback' THEN 'fallback' \
                  ELSE 'missing' END AS reason \
         FROM media_items mi \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
         WHERE l.type = 'tv' AND mi.season_id IS NULL AND mi.missing_since IS NULL \
           AND (mm.id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1) \
         ORDER BY mi.updated_at DESC",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find all media items (episodes) belonging to a season, ordered by episode number.
///
/// Loads every row for the given season without pagination — fine for repository
/// callers but a production TV-browsing endpoint should use a paginated variant
/// (to be added when TV endpoints are built).
// Used by this crate's tests only.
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
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_enrichable_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN tv_seasons tvs ON tvs.id = mi.season_id \
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE tvs.show_id = ?1 \
               AND mi.missing_since IS NULL \
               AND (mm.media_item_id IS NULL OR mm.provider = 'fallback' OR mm.needs_review = 1)",
    )
    .bind(show_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
/// falling back to the first episode of the next season (the lowest-numbered
/// season with a higher season number). Returns `None` when the given
/// episode is the last one of the show. Episodes with a NULL episode number
/// are excluded by the comparison.
///
/// Pure sequence resolution — it does not consult `playback_state`; the
/// caller (playback service) decides when an episode is "next up" (i.e. its
/// predecessor was completed).
pub async fn find_next_after_episode(
    pool: &SqlitePool,
    params: &NextEpisodeParams,
) -> Result<Option<MediaItem>, ModelError> {
    sqlx::query_as::<_, MediaItem>(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
         FROM media_items mi \
         JOIN tv_seasons ts ON ts.id = mi.season_id \
         WHERE ts.show_id = ?1 \
           AND (ts.season_number > ?2 OR (ts.season_number = ?2 AND mi.episode_number > ?3)) \
         ORDER BY ts.season_number, mi.episode_number \
         LIMIT 1",
    )
    .bind(params.show_id.clone())
    .bind(params.season_number)
    .bind(params.episode_number)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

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
/// the viewer's granted libraries (MAR-033).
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
/// the viewer's granted libraries (MAR-033).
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

/// Load media items by their ids, preserving no particular order.
///
/// Returns an empty `Vec` when `ids` is empty — no query is executed. Used by
/// the favorites listing to batch-load items after ordering the id list by
/// favorite recency.
pub async fn find_by_ids(pool: &SqlitePool, ids: &[ItemId]) -> Result<Vec<MediaItem>, ModelError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut builder = QueryBuilder::new(
        "SELECT id, library_id, path, size, mtime, missing_since, season_id, \
                    episode_number, album_id, track_number, created_at, updated_at \
             FROM media_items WHERE id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

// Batch operations — used by the scanner for bulk inserts/updates. Each
// function manages its own transaction; a single transaction avoids per-row
// fsync overhead (the dominant cold-start bottleneck).

/// Bulk-insert many media items in a single transaction.
///
/// Uses `INSERT OR IGNORE` so that a unique-constraint violation on one row
/// silently skips that row rather than aborting the entire batch. Returns the
/// number of rows actually inserted.
pub async fn insert_batch(
    write_actor: &WriteActorHandle,
    items: &[NewMediaItem],
) -> Result<u64, ModelError> {
    if items.is_empty() {
        return Ok(0);
    }

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::InsertBatch {
            items: items.to_vec(),
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Bulk-update size and mtime for many media items.
///
/// Each update is an individual statement; all are wrapped in a single
/// transaction so the fsync is amortised across every row.
pub async fn update_size_mtime_batch(
    write_actor: &WriteActorHandle,
    updates: &[(ItemId, i64, i64)], // (id, size, mtime)
) -> Result<(), ModelError> {
    if updates.is_empty() {
        return Ok(());
    }

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::UpdateSizeMtimeBatch {
            updates: updates.to_vec(),
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Bulk-clear `missing_since` for many media items (files reappeared).
pub async fn clear_missing_batch(
    write_actor: &WriteActorHandle,
    ids: &[ItemId],
) -> Result<(), ModelError> {
    if ids.is_empty() {
        return Ok(());
    }

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::ClearMissingBatch {
            item_ids: ids.to_vec(),
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Bulk-set `missing_since` for many media items (files gone missing).
pub async fn mark_missing_batch(
    write_actor: &WriteActorHandle,
    ids: &[ItemId],
    missing_since: i64,
) -> Result<(), ModelError> {
    if ids.is_empty() {
        return Ok(());
    }

    let (tx, rx) = oneshot::channel();
    write_actor
        .send_low(WriteCommand::MarkMissingBatch {
            item_ids: ids.to_vec(),
            missing_since,
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
