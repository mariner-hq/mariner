use super::model::Artist;
use crate::models::error::ModelError;
use crate::models::media_item::push_library_filter;
use crate::models::media_metadata::{push_content_rating_filter, push_content_rating_join};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{ArtistId, LibraryId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

/// Push `EXISTS (…visible track…)` for the artist `artist_id_expr`. An artist
/// has no `library_id`, so visibility derives from the tracks of its albums; the
/// predicates come from the shared helpers so this cannot drift from the track
/// listings.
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

/// Find the artists that have at least one track the viewer may see, ordered by
/// name. An artist whose every track is hidden is omitted rather than returned
/// with a zero count.
pub async fn find_all_visible(
    pool: &SqlitePool,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
    page: mariner_types::PageWindow,
) -> Result<Vec<Artist>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT a.id, a.name, a.provider_id, a.provider, a.created_at, a.updated_at \
         FROM artists a WHERE ",
    );
    push_visible_track_exists(&mut builder, restriction, allowed, "a.id");
    builder
        .push(" ORDER BY a.name, a.id LIMIT ")
        .push_bind(page.fetch_limit());
    builder.push(" OFFSET ").push_bind(page.offset());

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
    sqlx::query_as!(
        Artist,
        "SELECT id AS \"id!: ArtistId\", name AS \"name!: String\", \
                provider_id AS \"provider_id?: String\", provider AS \"provider?: String\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM artists WHERE id = ?1",
        &id
    )
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?
    .ok_or_else(|| ModelError::ArtistNotFound(id.to_string()))
}

/// Find an artist by its id, scoped to the viewer: an artist with no track the
/// viewer may see is reported as `ArtistNotFound`, the same no-existence-leak
/// result as a missing id.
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

// Used by the mariner crate's tests and this crate's tests via the test-utils feature.
#[cfg_attr(not(feature = "test-utils"), allow(dead_code))]
pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Option<Artist>, ModelError> {
    sqlx::query_as!(
        Artist,
        "SELECT id AS \"id!: ArtistId\", name AS \"name!: String\", \
                provider_id AS \"provider_id?: String\", provider AS \"provider?: String\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM artists WHERE name = ?1",
        name
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find an artist by name using the shared Unicode `normalize_name` rule before
/// the exact comparison against the stored normalized name.
pub async fn find_by_normalized_name(
    executor: impl sqlx::Executor<'_, Database = sqlx::Sqlite>,
    name: &str,
) -> Result<Option<Artist>, ModelError> {
    let key = mariner_types::normalize_name(name);
    sqlx::query_as!(
        Artist,
        "SELECT id AS \"id!: ArtistId\", name AS \"name!: String\", \
                provider_id AS \"provider_id?: String\", provider AS \"provider?: String\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM artists WHERE name = ?1",
        key
    )
    .fetch_optional(executor)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Delete an artist by its id; a foreign-key violation surfaces as
/// `DatabaseError` (e.g. the artist still has albums — `RESTRICT`).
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
