use super::*;

/// Count the browse entries tagged with each genre: one per movie/music item
/// plus one per distinct TV show (episodes never inflate it). Only genres with
/// at least one visible entry appear, so an invisible genre is absent, not zero.
pub async fn count_genre_browse_entries_batch(
    pool: &SqlitePool,
    genre_ids: &[GenreId],
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<std::collections::HashMap<GenreId, i64>, ModelError> {
    if genre_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    // Item branch counts one row per movie/music item; show branch counts one
    // per DISTINCT show. Both filter genre_id through the genre-id index.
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

/// Count the browse entries tagged with a single genre, mirroring the genre
/// listing's own rating and library filters so the detail card's count matches
/// the list it heads.
pub async fn count_genre_browse_entries(
    pool: &SqlitePool,
    genre_id: GenreId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    // Same two-branch count. Each branch filters on its OWN rating column so a
    // show is hidden only when the show's rating exceeds the max, never because
    // one tagged episode is harsher (the list shows the whole show).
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

/// Push a `?`-parameterized IN-list of genre ids.
fn push_genre_ids(builder: &mut QueryBuilder<Sqlite>, genre_ids: &[GenreId]) {
    let mut separated = builder.separated(", ");
    for id in genre_ids {
        separated.push_bind(id);
    }
}
