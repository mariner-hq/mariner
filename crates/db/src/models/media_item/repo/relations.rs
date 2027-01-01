use super::*;
use std::collections::HashMap;

#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_season_id(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as!(
        MediaItem,
        "SELECT id AS \"id!: ItemId\", \
                library_id AS \"library_id!: LibraryId\", \
                path AS \"path!: String\", \
                size AS \"size!: i64\", \
                mtime AS \"mtime!: i64\", \
                missing_since AS \"missing_since?: i64\", \
                season_id AS \"season_id?: SeasonId\", \
                episode_number AS \"episode_number?: i64\", \
                album_id AS \"album_id?: AlbumId\", \
                track_number AS \"track_number?: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM media_items WHERE season_id = ?1 ORDER BY episode_number",
        season_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// All episodes across a show's seasons, ordered by season then episode number.
/// Only season-linked items are returned; this loads every row (browsing should
/// use [`find_by_show_id_paginated`]).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn find_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<MediaItem>, ModelError> {
    sqlx::query_as!(
        MediaItem,
        "SELECT mi.id AS \"id!: ItemId\", \
                mi.library_id AS \"library_id!: LibraryId\", \
                mi.path AS \"path!: String\", \
                mi.size AS \"size!: i64\", \
                mi.mtime AS \"mtime!: i64\", \
                mi.missing_since AS \"missing_since?: i64\", \
                mi.season_id AS \"season_id?: SeasonId\", \
                mi.episode_number AS \"episode_number?: i64\", \
                mi.album_id AS \"album_id?: AlbumId\", \
                mi.track_number AS \"track_number?: i64\", \
                mi.created_at AS \"created_at!: i64\", \
                mi.updated_at AS \"updated_at!: i64\" \
         FROM media_items mi \
         JOIN tv_seasons ts ON ts.id = mi.season_id \
         WHERE ts.show_id = ?1 \
         ORDER BY ts.season_number, mi.episode_number",
        show_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Number of episodes per show across all of its seasons. One batched query
/// serves a whole listing page without loading any episode rows; empty
/// `show_ids` skips the query.
pub async fn count_by_show_ids(
    pool: &SqlitePool,
    show_ids: &[ShowId],
) -> Result<HashMap<ShowId, i64>, ModelError> {
    if show_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT ts.show_id, COUNT(*) \
         FROM media_items mi \
         JOIN tv_seasons ts ON ts.id = mi.season_id \
         WHERE ts.show_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in show_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(") GROUP BY ts.show_id");

    let rows: Vec<(ShowId, i64)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().collect())
}
// Used by tests via the test-utils feature.
/// Episodes of one season, paginated and ordered by episode number; `restriction`
/// optionally filters by content rating.
pub async fn find_by_season_id_paginated(
    pool: &SqlitePool,
    params: &FindBySeasonIdPaginated,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<MediaItem>, ModelError> {
    SeasonItems {
        season_id: &params.season_id,
        restriction,
        presentable_only: false,
    }
    .page(pool, params.offset, params.limit)
    .await
}

pub async fn count_by_season_id(
    pool: &SqlitePool,
    season_id: SeasonId,
    restriction: Option<&ContentRestriction>,
) -> Result<i64, ModelError> {
    SeasonItems {
        season_id: &season_id,
        restriction,
        presentable_only: false,
    }
    .count(pool)
    .await
}

/// Apply identical rating and title filters to the total and the page of episodes.
pub struct SeasonItems<'a> {
    pub season_id: &'a SeasonId,
    pub restriction: Option<&'a ContentRestriction>,
    pub presentable_only: bool,
}

impl SeasonItems<'_> {
    fn push_filters(&self, builder: &mut QueryBuilder<Sqlite>) {
        push_content_rating_join(builder, self.restriction, "mi.id");
        builder.push(" WHERE mi.season_id = ");
        builder.push_bind(self.season_id.clone());
        push_content_rating_filter(builder, self.restriction);
        if self.presentable_only {
            push_metadata_present_item(builder);
        }
    }

    pub async fn page(
        &self,
        pool: &SqlitePool,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<MediaItem>, ModelError> {
        let mut builder = QueryBuilder::<Sqlite>::new(
            "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, mi.created_at, mi.updated_at \
             FROM media_items mi",
        );
        self.push_filters(&mut builder);
        builder.push(" ORDER BY mi.episode_number, mi.id LIMIT ");
        builder.push_bind(limit);
        builder.push(" OFFSET ");
        builder.push_bind(offset);

        builder
            .build_query_as::<MediaItem>()
            .fetch_all(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))
    }

    pub async fn count(&self, pool: &SqlitePool) -> Result<i64, ModelError> {
        let mut builder = QueryBuilder::<Sqlite>::new("SELECT COUNT(*) FROM media_items mi");
        self.push_filters(&mut builder);

        let row: (i64,) = builder
            .build_query_as()
            .fetch_one(pool)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
        Ok(row.0)
    }
}

/// Episodes across every season of a show, paginated and ordered by season then
/// episode number; `restriction` optionally filters by content rating.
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
    builder.push(" ORDER BY ts.season_number, mi.episode_number, mi.id LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count episodes across every season of a show; `restriction` optionally filters
/// by content rating.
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

/// Tracks of an album, paginated and ordered by track number; `restriction`
/// filters by content rating (a no-op for music, whose ratings are always NULL).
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
    builder.push(" ORDER BY mi.track_number, mi.id LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count tracks in an album; `restriction` filters by content rating and `allowed`
/// restricts to the viewer's granted libraries.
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

/// Tracks by an artist across albums, paginated and ordered by album then track
/// number; `restriction` filters by content rating.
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
    builder.push(" ORDER BY a.title, mi.track_number, mi.id LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count all tracks by an artist; `restriction` filters by content rating and
/// `allowed` restricts to the viewer's granted libraries.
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
