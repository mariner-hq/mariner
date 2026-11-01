//! Multiprovider ID registry.
//!
//! A single polymorphic store mapping `(entity_type, provider, provider_key)`
//! → an internal entity id. This is what lets the same show, person, or genre
//! be recognised across TVDb and TMDb through shared remote ids (an IMDb id,
//! a direct `tvdb_id`/`tmdb_id`), instead of fuzzy name matching.
//!
//! Reads use the pool directly (sqlx). All writes go through the WriteActor's
//! generic commands (verify.sh guards against raw write SQL outside
//! `write_actor.rs`).

use crate::models::error::ModelError;
use crate::models::media_metadata::{
    push_content_rating_filter, push_content_rating_filter_on, push_content_rating_join,
};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{CompanyId, GenreId, ItemId, LibraryId, PersonId, ProviderIdRowId, SeasonId, ShowId};
use mariner_types::ContentRestriction;
use sqlx::{FromRow, SqliteConnection, SqlitePool};
use std::collections::HashMap;

/// The kind of entity a provider-id row points at. Mirrors the `entity_type`
/// CHECK constraint in `20260824000001_provider_ids.sql`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderIdEntity {
    Movie,
    Show,
    Season,
    Episode,
    Person,
    Genre,
    Company,
}

impl ProviderIdEntity {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProviderIdEntity::Movie => "movie",
            ProviderIdEntity::Show => "show",
            ProviderIdEntity::Season => "season",
            ProviderIdEntity::Episode => "episode",
            ProviderIdEntity::Person => "person",
            ProviderIdEntity::Genre => "genre",
            ProviderIdEntity::Company => "company",
        }
    }
}

/// A single row to insert/upsert into `provider_ids`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProviderId {
    pub entity_type: ProviderIdEntity,
    /// The internal entity id this row references — a uuid v7 id from
    /// media_items / tv_shows / tv_seasons / people / genres / companies.
    /// Music (artists/albums) has NO registry entity; the entity_type CHECK is
    /// the source of truth. Bare `String` is a deliberate /030
    /// exception: the column is polymorphic (it references whatever table
    /// `entity_type` names), so a typed newtype cannot exist here — recorded in
    ///
    pub entity_id: String,
    /// e.g. `"tvdb"`, `"tmdb"`, `"imdb"`, `"eidr"`.
    pub provider: String,
    /// The provider's key for this entity, canonical-scoped where the provider
    /// has a per-media-type prefix (e.g. `"tvdb-tv-1396"`, `"imdb-tt0903747"`).
    pub provider_key: String,
}

/// A `provider_ids` row as read back from the database.
#[derive(Debug, Clone, FromRow)]
pub struct ProviderId {
    pub id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub provider: String,
    pub provider_key: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, FromRow)]
struct EntityIdRow {
    entity_id: String,
}

/// Insert or update many provider-id rows through the WriteActor. Conflict is
/// on `(entity_type, provider, provider_key)`; on a collision the row's
/// `updated_at` is bumped (the id/entity binding is unchanged).
///
/// Note (L8): this sends one `GenericUpsert` per row — the production
/// enrichment path does NOT use it; `WriteActor::insert_entity_provider_ids`
/// writes the same rows in one multi-row upsert inside the actor. This repo
/// function exists for small/future external callers (manual tools, tests) and
/// can move to a multi-row command if a hot caller ever appears.
pub async fn upsert_many(
    write_actor: &WriteActorHandle,
    rows: &[NewProviderId],
) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;
    for row in rows {
        write_actor
            .upsert(
                WritePriority::Low,
                TableName::ProviderIds,
                vec![
                    "id",
                    "entity_type",
                    "entity_id",
                    "provider",
                    "provider_key",
                    "created_at",
                    "updated_at",
                ],
                vec![
                    SqlValue::text(ProviderIdRowId::new().to_string()),
                    SqlValue::text(row.entity_type.as_str()),
                    SqlValue::text(row.entity_id.clone()),
                    // Provider SOURCE names are normalized to lowercase at the
                    // registry boundary (TVDb emits "IMDB"/"TheMovieDB.com",
                    // TMDb emits "imdb"/"tmdb") so the same id bridges across
                    // providers (D2). Keys are NOT normalized (EIDR ids are
                    // case-significant).
                    SqlValue::text(row.provider.to_ascii_lowercase()),
                    SqlValue::text(row.provider_key.clone()),
                    SqlValue::integer(now),
                    SqlValue::integer(now),
                ],
                vec!["entity_type", "provider", "provider_key"],
                vec!["updated_at"],
            )
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    }
    Ok(())
}

/// Resolve the internal entity id(s) bound to a specific provider key.
pub async fn find_entity_ids_by_key(
    pool: &SqlitePool,
    entity_type: ProviderIdEntity,
    provider: &str,
    provider_key: &str,
) -> Result<Vec<String>, ModelError> {
    let rows: Vec<EntityIdRow> = sqlx::query_as(
        "SELECT entity_id FROM provider_ids \
         WHERE entity_type = ?1 AND provider = ?2 AND provider_key = ?3",
    )
    .bind(entity_type.as_str())
    // Lowercased for symmetry with the insert-side normalization.
    .bind(provider.to_ascii_lowercase())
    .bind(provider_key)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|r| r.entity_id).collect())
}

/// Resolve which of several `(provider, provider_key)` candidates already
/// exist in the viewer's library scope — the request explorer's “In library”
/// tag.
///
/// Only movies/shows participate (the entities a request can point at). The
/// optional `allowed_libraries` slice is the standard-account grant filter;
/// `None` means an admin (unrestricted). An empty grant list returns no
/// matches without touching the database. `restriction` is the viewer's
/// parental ceiling: movies are rated through `media_metadata`, shows on the
/// `tv_shows` row itself — the same predicates every browse surface uses.
pub async fn find_existing_keys(
    pool: &SqlitePool,
    entity_type: ProviderIdEntity,
    candidates: &[(String, String)],
    allowed_libraries: Option<&[LibraryId]>,
    restriction: Option<&ContentRestriction>,
) -> Result<HashMap<(String, String), String>, ModelError> {
    if candidates.is_empty() {
        return Ok(HashMap::new());
    }
    if allowed_libraries.is_some_and(|libraries| libraries.is_empty()) {
        return Ok(HashMap::new());
    }
    let table = match entity_type {
        ProviderIdEntity::Movie => "media_items",
        ProviderIdEntity::Show => "tv_shows",
        // The other entity types cannot be the target of a request.
        ProviderIdEntity::Season
        | ProviderIdEntity::Episode
        | ProviderIdEntity::Person
        | ProviderIdEntity::Genre
        | ProviderIdEntity::Company => return Ok(HashMap::new()),
    };
    let is_movie = matches!(entity_type, ProviderIdEntity::Movie);

    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!(
        "SELECT pi.provider, pi.provider_key, pi.entity_id \
         FROM provider_ids pi \
         JOIN {table} e ON e.id = pi.entity_id"
    ));
    if is_movie {
        // Movies carry the rating on media_metadata; the join is a no-op for
        // an unrestricted viewer.
        push_content_rating_join(&mut builder, restriction, "e.id");
    }
    builder.push(" WHERE pi.entity_type = ");
    builder.push_bind(entity_type.as_str());
    builder.push(" AND (pi.provider, pi.provider_key) IN ");
    builder.push_tuples(candidates, |mut bound, (provider, key)| {
        // Provider SOURCE names are normalized at the registry boundary
        // (insert side); lowercase for symmetry.
        bound.push_bind(provider.to_ascii_lowercase());
        bound.push_bind(key);
    });
    if let Some(libraries) = allowed_libraries {
        builder.push(" AND e.library_id IN ");
        builder.push_tuples(libraries, |mut bound, library_id| {
            bound.push_bind(library_id.to_string());
        });
    }
    if is_movie {
        push_content_rating_filter(&mut builder, restriction);
    } else {
        // Series are rated at the show level, so the row itself carries it.
        push_content_rating_filter_on(&mut builder, restriction, "e.content_rating");
    }

    let rows: Vec<(String, String, String)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|(provider, key, entity_id)| ((provider, key), entity_id))
        .collect())
}

/// Resolve the internal entity id(s) bound to any of several candidate
/// `(provider, provider_key)` pairs — used to reconcile through shared remote
/// ids (e.g. the same IMDb id seen coming from both TVDb and TMDb).
///
/// Pool-based variant (service/enrichment layer).
pub async fn find_entity_ids_by_keys(
    pool: &SqlitePool,
    entity_type: ProviderIdEntity,
    candidates: &[(String, String)],
) -> Result<Vec<String>, ModelError> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    // `candidates` here are provider ids read from provider responses or our
    // own registry — not HTTP-facing free text — so building the IN-list with
    // binds is safe. This is a read query and is allowed to live in the repo.
    let mut builder = entity_id_keys_builder(entity_type, candidates);
    let rows: Vec<EntityIdRow> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|r| r.entity_id).collect())
}

/// Connection-based variant of [`find_entity_ids_by_keys`] — for the WriteActor,
/// which owns a single `&mut SqliteConnection` and needs to reconcile before
/// writing, on that same serial connection.
pub async fn find_entity_ids_by_keys_on(
    conn: &mut SqliteConnection,
    entity_type: ProviderIdEntity,
    candidates: &[(String, String)],
) -> Result<Vec<String>, ModelError> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let mut builder = entity_id_keys_builder(entity_type, candidates);
    let rows: Vec<EntityIdRow> = builder
        .build_query_as()
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|r| r.entity_id).collect())
}

/// Build the `QueryBuilder` for the dynamic `SELECT entity_id, provider,
/// provider_key... WHERE entity_type = ? AND (provider, provider_key) IN
/// ((?, ?),...)`. The row-value IN keeps the expression-tree depth constant
/// however many candidates are bound — the old per-candidate OR chain grew
/// ~3 nodes per term, defeating the `idx_provider_ids_key` index and, for a
/// big movie's 500-700 cast/crew/genre/company ids, exceeding SQLite's
/// 1000-depth limit. Provider sources are lowercased for symmetry with the
/// insert-side normalization; `ORDER BY entity_id` keeps the reuse pick
/// deterministic when candidates match multiple rows.
fn entity_id_keys_builder(
    entity_type: ProviderIdEntity,
    candidates: &[(String, String)],
) -> sqlx::QueryBuilder<sqlx::Sqlite> {
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT entity_id, provider, provider_key FROM provider_ids WHERE entity_type = ",
    );
    builder.push_bind(entity_type.as_str());
    builder.push(" AND (provider, provider_key) IN ");
    builder.push_tuples(candidates, |mut b, (provider, key)| {
        // Lowercased for symmetry with the insert-side normalization; the
        // `ORDER BY` makes the reuse pick deterministic when candidates match
        // multiple rows.
        b.push_bind(provider.to_ascii_lowercase());
        b.push_bind(key);
    });
    builder.push(" ORDER BY entity_id");
    builder
}

/// Batched variant of [`find_entity_ids_by_keys_on`] for the WriteActor's
/// id-first reconcile: ONE query covering every candidate across a whole
/// batch of members (cast + crew + genres + companies), returning a
/// `(provider, provider_key) → entity_id` map. Per-member OR-chain lookups
/// become one index-backed query per item.
pub async fn find_entity_ids_with_keys_on(
    conn: &mut SqliteConnection,
    entity_type: ProviderIdEntity,
    candidates: &[(String, String)],
) -> Result<std::collections::HashMap<(String, String), String>, ModelError> {
    if candidates.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let mut builder = entity_id_keys_builder(entity_type, candidates);
    let rows: Vec<(String, String, String)> = builder
        .build_query_as()
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|(entity_id, provider, provider_key)| ((provider, provider_key), entity_id))
        .collect())
}

/// All provider-id rows for one entity (e.g. to display provenance).
pub async fn find_ids_for_entity(
    pool: &SqlitePool,
    entity_type: ProviderIdEntity,
    entity_id: &str,
) -> Result<Vec<ProviderId>, ModelError> {
    sqlx::query_as::<_, ProviderId>(
        "SELECT id, entity_type, entity_id, provider, provider_key, created_at, updated_at \
         FROM provider_ids WHERE entity_type = ?1 AND entity_id = ?2 \
         ORDER BY provider, provider_key",
    )
    .bind(entity_type.as_str())
    .bind(entity_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Remove every provider-id row for an entity. Called by the WriteActor delete
/// handlers (media_items / tv_shows / tv_seasons / people / genres /
/// companies) — the polymorphic-FK cleanup invariant for `provider_ids` (it
/// has no SQL FK). Music (artists/albums) has no registry entity.
pub async fn delete_for_entity(
    write_actor: &WriteActorHandle,
    entity_type: ProviderIdEntity,
    entity_id: &str,
) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::ProviderIds,
            vec!["entity_type", "entity_id"],
            vec![
                SqlValue::text(entity_type.as_str()),
                SqlValue::text(entity_id),
            ],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Convenience converters from the typed domain ids so call sites stay tidy
/// (the registry stores a plain string because the column is polymorphic).
pub fn item_ref(id: &ItemId) -> String {
    id.to_string()
}
pub fn show_ref(id: &ShowId) -> String {
    id.to_string()
}
pub fn season_ref(id: &SeasonId) -> String {
    id.to_string()
}
pub fn person_ref(id: &PersonId) -> String {
    id.to_string()
}
pub fn genre_ref(id: &GenreId) -> String {
    id.to_string()
}
pub fn company_ref(id: &CompanyId) -> String {
    id.to_string()
}

#[cfg(test)]
mod tests;
