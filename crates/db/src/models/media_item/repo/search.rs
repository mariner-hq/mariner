//! MediaItem repository — search.

use super::*;

/// Build a safe FTS5 `MATCH` string from free user input.
///
/// Input is split on non-alphanumeric boundaries so no FTS operator or quote
/// in the query can reach the parser; every token is quoted, and the final
/// token gets a `*` prefix so as-you-type matches partial words. Returns `None`
/// for input with no usable tokens (the caller treats that as "no results").
pub fn fts_query(input: &str) -> Option<String> {
    let mut tokens: Vec<String> = input
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_lowercase)
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let last = tokens.len() - 1;
    let parts: Vec<String> = tokens
        .drain(..)
        .enumerate()
        .map(|(index, token)| {
            let escaped = token.replace('"', "\"\"");
            if index == last {
                format!("\"{escaped}\"*")
            } else {
                format!("\"{escaped}\"")
            }
        })
        .collect();
    Some(parts.join(" "))
}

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
    let Some(match_query) = fts_query(query) else {
        return Ok(0);
    };
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM (SELECT mi.id AS id \
             FROM media_items mi \
             JOIN media_metadata mm ON mm.media_item_id = mi.id \
             JOIN libraries l ON l.id = mi.library_id \
             WHERE mi.season_id IS NULL AND (mi.id IN \
                 (SELECT entity_id FROM search_index WHERE entity_type = 'item' AND search_index MATCH ",
    );
    builder.push_bind(match_query);
    builder.push(
        ") OR EXISTS (SELECT 1 FROM media_item_cast mic \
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
    builder.push(")");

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
    let Some(match_query) = fts_query(query) else {
        return Ok(Vec::new());
    };
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT * FROM (WITH item_fts AS \
             (SELECT entity_id, bm25(search_index) AS rank FROM search_index \
              WHERE entity_type = 'item' AND search_index MATCH ",
    );
    builder.push_bind(match_query.clone());
    builder.push(
        "), show_fts AS \
             (SELECT entity_id, bm25(search_index) AS rank FROM search_index \
              WHERE entity_type = 'show' AND search_index MATCH ",
    );
    builder.push_bind(match_query);
    builder.push(
        ") \
         SELECT 'item' AS result_kind, mi.id AS result_id, mm.title AS sort_title, item_fts.rank AS rank \
         FROM media_items mi \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN item_fts ON item_fts.entity_id = mi.id \
         WHERE mi.season_id IS NULL AND (item_fts.entity_id IS NOT NULL OR EXISTS (SELECT 1 FROM media_item_cast mic \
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
         SELECT 'show' AS result_kind, ts.id AS result_id, ts.title AS sort_title, show_fts.rank AS rank \
         FROM tv_shows ts \
         LEFT JOIN show_fts ON show_fts.entity_id = ts.id \
         WHERE (show_fts.entity_id IS NOT NULL OR EXISTS (SELECT 1 FROM tv_seasons tvs \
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
    builder.push(") ORDER BY rank IS NULL, rank, sort_title, result_kind, result_id LIMIT ");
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

#[cfg(test)]
mod tests {
    use super::fts_query;

    #[test]
    fn prefixes_the_last_token_and_quotes_every_token() {
        assert_eq!(fts_query("incept"), Some("\"incept\"*".to_owned()));
        assert_eq!(
            fts_query("the dark knight"),
            Some("\"the\" \"dark\" \"knight\"*".to_owned())
        );
    }

    #[test]
    fn neutralizes_fts_operators_and_quotes() {
        // FTS syntax characters never reach the parser: they are split out or
        // escaped, so a query can never be a syntax error or an injection.
        assert_eq!(
            fts_query("a\"b AND c"),
            Some("\"a\" \"b\" \"and\" \"c\"*".to_owned())
        );
        assert_eq!(fts_query("***"), None);
        assert_eq!(fts_query("   "), None);
    }
}
