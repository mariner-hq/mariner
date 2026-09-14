use super::model::Album;
use crate::domain::{AlbumId, ArtistId, LibraryId};
use crate::models::error::ModelError;
use crate::models::media_item::push_library_filter;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::parental::ContentRestriction;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Find an album by its id, unscoped — the viewer-scoped read is
/// [`find_by_id_visible`].
// Used by this crate's tests and test_support only (production goes through the visible read).
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_by_id(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    id: AlbumId,
) -> Result<Album, ModelError> {
    sqlx::query_as::<_, Album>(
        "SELECT id, artist_id, title, year, provider_id, created_at, updated_at \
             FROM albums WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::AlbumNotFound(id.to_string()))
}

/// Find all albums belonging to an artist, ordered by year then title.
// Used by the mariner crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_by_artist_id(
    pool: &SqlitePool,
    artist_id: ArtistId,
) -> Result<Vec<Album>, ModelError> {
    sqlx::query_as::<_, Album>(
        "SELECT id, artist_id, title, year, provider_id, created_at, updated_at \
             FROM albums WHERE artist_id = ?1 ORDER BY year, title",
    )
    .bind(artist_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find an album by artist id and title, returning `None` if no match.
pub async fn find_by_artist_id_and_title(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    artist_id: ArtistId,
    title: &str,
) -> Result<Option<Album>, ModelError> {
    sqlx::query_as::<_, Album>(
        "SELECT id, artist_id, title, year, provider_id, created_at, updated_at \
             FROM albums WHERE artist_id = ?1 AND title = ?2",
    )
    .bind(artist_id)
    .bind(title)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Push `EXISTS (…visible track…)` for an album identified by
/// `album_id_expr`.
///
/// An album carries no `library_id` of its own, so its visibility is derived
/// from its tracks: an album is visible when at least one track
/// (`media_items.album_id`) lives in a granted library and passes the viewer's
/// content ceiling. The grant and rating predicates come from the shared
/// helpers ([`push_library_filter`], [`push_content_rating_join`],
/// [`push_content_rating_filter`]) so this surface cannot drift from the
/// track listings.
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
/// viewer may see is reported as `AlbumNotFound` — the same no-existence-leak
/// result as a missing id (ADR-061).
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
/// see, ordered by year then title.
///
/// An album is visible only when one of its tracks lives in a granted library
/// and passes the viewer's content ceiling (`allowed`/`restriction`), so an
/// album whose every track is hidden is omitted rather than returned empty.
pub async fn find_by_artist_id_visible(
    pool: &SqlitePool,
    artist_id: ArtistId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<Vec<Album>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT al.id, al.artist_id, al.title, al.year, al.provider_id, \
                al.created_at, al.updated_at \
         FROM albums al WHERE al.artist_id = ",
    );
    builder.push_bind(artist_id);
    builder.push(" AND ");
    push_visible_track_exists(&mut builder, restriction, allowed, "al.id");
    builder.push(" ORDER BY al.year, al.title");

    builder
        .build_query_as::<Album>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Batch-count the albums the viewer may see per artist — one query instead
/// of N.
///
/// An album counts once when at least one of its tracks lives in a granted
/// library and passes the viewer's content ceiling, so the count on an artist
/// card matches the album list the card opens. Returns a map from artist_id →
/// count; artists with no visible album are omitted. Returns an empty map
/// when `artist_ids` is empty — no query is executed.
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

/// Delete an album by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the album still has linked media_items — `ON DELETE RESTRICT`).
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
