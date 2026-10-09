//! MediaItem repository — search.

use super::*;

/// Matches the effective metadata title (not the raw filename) **or** any
/// cast/crew member whose name contains the query. Episodes are excluded —
/// TV search results surface as shows (see [`search_matches`]). Uses simple
/// `LIKE '%query%'` matching — not FTS5 (deferred to a future task).
/// `restriction` optionally filters by content rating. `allowed` restricts to
/// the viewer's granted libraries — `None` (admins) is unrestricted.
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
    push_metadata_present_item(&mut builder);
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
/// granted libraries.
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
    push_metadata_present_item(&mut builder);

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Run a union query and decode its rows into typed matches.
pub async fn fetch_matches(
    pool: &SqlitePool,
    mut builder: QueryBuilder<Sqlite>,
) -> Result<Vec<SearchMatch>, ModelError> {
    let rows = builder
        .build_query_as::<UnionRow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rows.into_iter().map(SearchMatch::try_from).collect()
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
/// granted libraries — `None` (admins) is unrestricted.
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
    push_metadata_present_item(&mut builder);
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
    push_metadata_present_show(&mut builder);
    builder.push(" ORDER BY sort_title, result_kind, result_id LIMIT ");
    builder.push_bind(limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);

    fetch_matches(pool, builder).await
}

/// The raw `result_kind`/`result_id` row shape every union query selects,
/// decoded in [`fetch_matches`] into the typed [`SearchMatch`].
#[derive(sqlx::FromRow)]
struct UnionRow {
    result_kind: ResultKind,
    result_id: String,
}

impl TryFrom<UnionRow> for SearchMatch {
    type Error = ModelError;

    fn try_from(row: UnionRow) -> Result<Self, Self::Error> {
        match row.result_kind {
            ResultKind::Item => Ok(SearchMatch::Item(ItemId::parse_str(&row.result_id)?)),
            ResultKind::Show => Ok(SearchMatch::Show(ShowId::parse_str(&row.result_id)?)),
        }
    }
}
