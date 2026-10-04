//! MediaItem repository — browse.

use super::*;

/// Count the **browse entries** tagged with each genre — the number a genre
/// card/header should show: one per movie/music item, plus one per distinct TV
/// show (episodes never inflate it).
///
/// A show counts once regardless of how many of its episodes carry the genre
/// tag, so "30 Drama episodes" reads as "1 Drama show". Returns an empty map
/// when `genre_ids` is empty — no query is executed.
///
/// `restriction` filters items on `mm.content_rating` and shows on
/// `show.content_rating`; `allowed` restricts to the viewer's granted libraries
/// (`None` = unrestricted). Only genres with at least one visible entry appear
/// in the result, so a genre the viewer cannot see is absent rather than zero.
pub async fn count_genre_browse_entries_batch(
    pool: &SqlitePool,
    genre_ids: &[GenreId],
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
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
             LEFT JOIN media_metadata mm ON mm.media_item_id = mi.id \
             WHERE mi.season_id IS NULL AND mig.genre_id IN (",
    );
    push_genre_ids(&mut builder, genre_ids);
    builder.push(")");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
    builder.push(
        " GROUP BY mig.genre_id \
         UNION ALL \
         SELECT mig.genre_id, COUNT(DISTINCT ts.show_id) AS cnt \
         FROM media_item_genres mig \
         JOIN media_items mi ON mi.id = mig.media_item_id \
         JOIN tv_seasons ts ON ts.id = mi.season_id \
         JOIN tv_shows show ON show.id = ts.show_id \
         WHERE mig.genre_id IN (",
    );
    push_genre_ids(&mut builder, genre_ids);
    builder.push(")");
    push_library_filter(&mut builder, allowed, "show");
    push_content_rating_filter_on(&mut builder, restriction, "show.content_rating");
    builder.push(" GROUP BY mig.genre_id) GROUP BY genre_id");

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

/// Count the browse entries tagged with a single genre — see
/// [`count_genre_browse_entries_batch`].
///
/// `restriction` filters items on `mm.content_rating` and shows on
/// `show.content_rating`, mirroring the genre-items listing, so a restricted
/// user sees the same count on the genre detail card as the list it heads.
/// `allowed` restricts to the viewer's granted libraries (`None` =
/// unrestricted) so the count is the viewer's, not the server's.
pub async fn count_genre_browse_entries(
    pool: &SqlitePool,
    genre_id: GenreId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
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
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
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
    push_library_filter(&mut builder, allowed, "show");
    push_content_rating_filter_on(&mut builder, restriction, "show.content_rating");
    builder.push(")");

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Push a `?`-parameterized IN-list of genre ids into a query builder.
fn push_genre_ids(builder: &mut QueryBuilder<Sqlite>, genre_ids: &[GenreId]) {
    let mut separated = builder.separated(", ");
    for id in genre_ids {
        separated.push_bind(id);
    }
}
