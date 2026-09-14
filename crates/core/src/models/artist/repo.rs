use super::model::Artist;
use crate::domain::{ArtistId, LibraryId};
use crate::models::error::ModelError;
use crate::models::media_item::push_library_filter;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::parental::ContentRestriction;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Push `EXISTS (…visible track…)` for an artist identified by
/// `artist_id_expr`.
///
/// An artist carries no `library_id` of its own, so its visibility is derived
/// from its tracks: an artist is visible when at least one track of one of
/// their albums (`media_items.album_id` → `albums.artist_id`) lives in a
/// granted library and passes the viewer's content ceiling. The grant and
/// rating predicates come from the shared helpers ([`push_library_filter`],
/// [`push_content_rating_join`], [`push_content_rating_filter`]) so this
/// surface cannot drift from the track listings.
fn push_visible_track_exists(
    builder: &mut QueryBuilder<Sqlite>,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
    artist_id_expr: &str,
) {
    builder.push("EXISTS (SELECT 1 FROM media_items mi JOIN albums al ON al.id = mi.album_id");
    push_content_rating_join(builder, restriction, "mi.id");
    builder.push(" WHERE al.artist_id = ");
    builder.push(artist_id_expr);
    push_library_filter(builder, allowed, "mi");
    push_content_rating_filter(builder, restriction);
    builder.push(")");
}

/// Find the artists that have at least one track the viewer may see, ordered
/// by name.
///
/// An artist is visible only when one of their tracks lives in a granted
/// library and passes the viewer's content ceiling (`allowed`/`restriction`),
/// so an artist whose every track is hidden is omitted rather than returned
/// with a zero count.
pub async fn find_all_visible(
    pool: &SqlitePool,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<Vec<Artist>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT a.id, a.name, a.provider_id, a.provider, a.created_at, a.updated_at \
         FROM artists a WHERE ",
    );
    push_visible_track_exists(&mut builder, restriction, allowed, "a.id");
    builder.push(" ORDER BY a.name");

    builder
        .build_query_as::<Artist>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find an artist by its id, unscoped — the viewer-scoped read is
/// [`find_by_id_visible`].
// Used by this crate's tests only (the production paths go through the visible read).
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_by_id(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    id: ArtistId,
) -> Result<Artist, ModelError> {
    sqlx::query_as::<_, Artist>(
        "SELECT id, name, provider_id, provider, created_at, updated_at \
             FROM artists WHERE id = ?1",
    )
    .bind(&id)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::ArtistNotFound(id.to_string()))
}

/// Find an artist by its id, scoped to the viewer: an artist with no track the
/// viewer may see is reported as `ArtistNotFound` — the same no-existence-leak
/// result as a missing id (ADR-061).
pub async fn find_by_id_visible(
    pool: &SqlitePool,
    id: ArtistId,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<Artist, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT a.id, a.name, a.provider_id, a.provider, a.created_at, a.updated_at \
         FROM artists a WHERE a.id = ",
    );
    builder.push_bind(id.clone());
    builder.push(" AND ");
    push_visible_track_exists(&mut builder, restriction, allowed, "a.id");

    builder
        .build_query_as::<Artist>()
        .fetch_optional(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?
        .ok_or_else(|| ModelError::ArtistNotFound(id.to_string()))
}

/// Find an artist by name (case-sensitive exact match).
// Used by the mariner crate's tests and this crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Option<Artist>, ModelError> {
    sqlx::query_as::<_, Artist>(
        "SELECT id, name, provider_id, provider, created_at, updated_at \
             FROM artists WHERE name = ?1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find an artist by name (case-insensitive), returning `None` if no match.
/// Used by the enrichment pipeline to avoid duplicates from providers with
/// inconsistent casing.
pub async fn find_by_name_case_insensitive(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    name: &str,
) -> Result<Option<Artist>, ModelError> {
    sqlx::query_as::<_, Artist>(
        "SELECT id, name, provider_id, provider, created_at, updated_at \
             FROM artists WHERE LOWER(name) = LOWER(?1)",
    )
    .bind(name)
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete an artist by its id.
///
/// Returns `DatabaseError` if a foreign key constraint is triggered
/// (e.g. the artist still has albums — `ON DELETE RESTRICT`).
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn delete(write_actor: &WriteActorHandle, id: ArtistId) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::Artists,
            vec!["id"],
            vec![SqlValue::text(id.to_string())],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
