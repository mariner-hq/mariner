use super::model::Album;
use crate::models::error::ModelError;
use crate::models::media_item::push_library_filter;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{AlbumId, ArtistId, LibraryId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Find an album by its id, unscoped — the viewer-scoped read is
/// [`find_by_id_visible`].
// Used by this crate's tests and test_support only (production goes through the visible read).
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_by_id(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    id: AlbumId,
) -> Result<Album, ModelError> {
    sqlx::query_as!(
        Album,
        "SELECT id AS \"id!: AlbumId\", artist_id AS \"artist_id!: ArtistId\", \
                title AS \"title!: String\", year AS \"year?: i64\", \
                provider_id AS \"provider_id?: String\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM albums WHERE id = ?1",
        &id
    )
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::AlbumNotFound(id.to_string()))
}

// Used by the mariner crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_by_artist_id(
    pool: &SqlitePool,
    artist_id: ArtistId,
) -> Result<Vec<Album>, ModelError> {
    sqlx::query_as!(
        Album,
        "SELECT id AS \"id!: AlbumId\", artist_id AS \"artist_id!: ArtistId\", \
                title AS \"title!: String\", year AS \"year?: i64\", \
                provider_id AS \"provider_id?: String\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM albums WHERE artist_id = ?1 ORDER BY year, title",
        artist_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn find_by_artist_id_and_title(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    artist_id: ArtistId,
    title: &str,
) -> Result<Option<Album>, ModelError> {
    sqlx::query_as!(
        Album,
        "SELECT id AS \"id!: AlbumId\", artist_id AS \"artist_id!: ArtistId\", \
                title AS \"title!: String\", year AS \"year?: i64\", \
                provider_id AS \"provider_id?: String\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM albums WHERE artist_id = ?1 AND title = ?2",
        artist_id,
        title
    )
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Push `EXISTS (…visible track…)` for the album `album_id_expr`. An album has
/// no `library_id`, so visibility derives from its tracks; the grant and rating
/// predicates come from the shared helpers so this cannot drift from the track
/// listings.
fn push_visible_track_exists(
    builder: &mut QueryBuilder<Sqlite>,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
    album_id_expr: &str,
) {
    builder.push("EXISTS (SELECT 1 FROM media_items mi");
    push_content_rating_join(builder, restriction, "mi.id");
    builder.push(" WHERE mi.album_id = ");
    builder.push(album_id_expr);
    push_library_filter(builder, allowed, "mi");
    push_content_rating_filter(builder, restriction);
    builder.push(")");
}

/// Find an album by its id, scoped to the viewer: an album with no track the
/// viewer may see is reported as `AlbumNotFound`, the same no-existence-leak
/// result as a missing id.
pub async fn find_by_id_visible(
    pool: &SqlitePool,
    id: AlbumId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<Album, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT al.id, al.artist_id, al.title, al.year, al.provider_id, \
                al.created_at, al.updated_at \
         FROM albums al WHERE al.id = ",
    );
    builder.push_bind(id.clone());
    builder.push(" AND ");
    push_visible_track_exists(&mut builder, restriction, allowed, "al.id");

    builder
        .build_query_as::<Album>()
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?
        .ok_or_else(|| ModelError::AlbumNotFound(id.to_string()))
}

/// Find the albums of an artist that have at least one track the viewer may
/// see, ordered by year then title. An album whose every track is hidden is
/// omitted rather than returned empty.
pub async fn find_by_artist_id_visible(
    pool: &SqlitePool,
    artist_id: ArtistId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
    page: mariner_types::PageWindow,
) -> Result<Vec<Album>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT al.id, al.artist_id, al.title, al.year, al.provider_id, \
                al.created_at, al.updated_at \
         FROM albums al WHERE al.artist_id = ",
    );
    builder.push_bind(artist_id);
    builder.push(" AND ");
    push_visible_track_exists(&mut builder, restriction, allowed, "al.id");
    builder
        .push(" ORDER BY al.year, al.title, al.id LIMIT ")
        .push_bind(page.fetch_limit());
    builder.push(" OFFSET ").push_bind(page.offset());

    builder
        .build_query_as::<Album>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Batch-count the visible albums per artist in one query. An album counts once
/// when at least one track is visible, so an artist card's count matches the
/// album list it opens; an empty `artist_ids` runs no query.
pub async fn counts_by_artist_ids_visible(
    pool: &SqlitePool,
    artist_ids: &[ArtistId],
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<std::collections::HashMap<ArtistId, i64>, ModelError> {
    if artist_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }

    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT al.artist_id, COUNT(*) FROM albums al WHERE al.artist_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in artist_ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(") AND ");
    push_visible_track_exists(&mut builder, restriction, allowed, "al.id");
    builder.push(" GROUP BY al.artist_id");

    let rows: Vec<(ArtistId, i64)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(rows.into_iter().collect())
}

/// Delete an album by its id; a foreign-key violation surfaces as
/// `DatabaseError` (e.g. the album still has linked media items — `RESTRICT`).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: AlbumId) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::Albums,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
