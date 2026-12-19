//! Polymorphic registry mapping `(entity_type, provider, provider_key)` to an
//! internal entity id, so one show, person, or genre is recognised across TVDb
//! and TMDb through shared remote ids instead of fuzzy name matching.
//!
//! Reads use the pool directly; all writes go through the WriteActor.

use crate::models::error::ModelError;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{CompanyId, GenreId, ItemId, PersonId, ProviderIdRowId, SeasonId, ShowId};
use sqlx::{FromRow, SqliteConnection, SqlitePool};

/// The entity kind a provider-id row points at; must match the `entity_type`
/// CHECK constraint on the table.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProviderId {
    pub entity_type: ProviderIdEntity,
    /// The internal entity id — deliberately a bare `String` because the column
    /// is polymorphic (it references whichever table `entity_type` names), so no
    /// typed newtype can exist. Music has no registry entity.
    pub entity_id: String,
    /// Provider source slug, e.g. `"tvdb"`, `"tmdb"`, `"imdb"`, `"eidr"`.
    pub provider: String,
    /// The provider's key, canonical-scoped where it uses a per-media-type
    /// prefix (e.g. `"tvdb-tv-1396"`, `"imdb-tt0903747"`).
    pub provider_key: String,
}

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

/// Insert or update many rows, conflicting on
/// `(entity_type, provider, provider_key)`; on a collision only `updated_at` is
/// bumped, never the entity binding.
///
/// Sends one `GenericUpsert` per row: the enrichment path instead calls
/// `WriteActor::insert_entity_provider_ids`, which does one multi-row upsert.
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
                    // Provider sources are lowercased here (TVDb emits "IMDB",
                    // TMDb emits "imdb") so the same id bridges across providers;
                    // keys are NOT normalized because EIDR ids are
                    // case-significant.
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

/// Resolve the internal entity id(s) bound to one provider key.
pub async fn find_entity_ids_by_key(
    pool: &SqlitePool,
    entity_type: ProviderIdEntity,
    provider: &str,
    provider_key: &str,
) -> Result<Vec<String>, ModelError> {
    let rows = sqlx::query_as!(
        EntityIdRow,
        "SELECT entity_id AS \"entity_id!: String\" FROM provider_ids \
         WHERE entity_type = ?1 AND provider = ?2 AND provider_key = ?3",
        entity_type.as_str(),
        // Lowercased for symmetry with the insert-side normalization.
        provider.to_ascii_lowercase(),
        provider_key
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|r| r.entity_id).collect())
}

/// Resolve entity ids for any of several candidate `(provider, provider_key)`
/// pairs — used to reconcile through shared remote ids (the same IMDb id seen
/// coming from both TVDb and TMDb).
pub async fn find_entity_ids_by_keys(
    pool: &SqlitePool,
    entity_type: ProviderIdEntity,
    candidates: &[(String, String)],
) -> Result<Vec<String>, ModelError> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    // `candidates` come from provider responses or our own registry, not
    // HTTP-facing free text, so the IN-list is bind-only.
    let mut builder = entity_id_keys_builder(entity_type, candidates);
    let rows: Vec<EntityIdRow> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(rows.into_iter().map(|r| r.entity_id).collect())
}

/// Connection-based variant of [`find_entity_ids_by_keys`], for the WriteActor,
/// which owns a single `&mut SqliteConnection` and reconciles before writing on
/// that same serial connection.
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

/// Builds the dynamic `(provider, provider_key) IN ((?, ?), …)` lookup. The
/// row-value IN keeps expression-tree depth constant, where a per-candidate OR
/// chain grew ~3 nodes per term — defeating `idx_provider_ids_key` and blowing
/// SQLite's 1000-depth limit for a big item's 500-700 ids.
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
        // Lowercased for symmetry with the insert side; the `ORDER BY` makes
        // the reuse pick deterministic when candidates match multiple rows.
        b.push_bind(provider.to_ascii_lowercase());
        b.push_bind(key);
    });
    builder.push(" ORDER BY entity_id");
    builder
}

/// Batched variant of [`find_entity_ids_by_keys_on`] returning a
/// `(provider, provider_key) → entity_id` map, so the WriteActor's whole member
/// batch (cast + crew + genres + companies) is one index-backed query.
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

/// All provider-id rows for one entity, ordered for stable provenance display.
pub async fn find_ids_for_entity(
    pool: &SqlitePool,
    entity_type: ProviderIdEntity,
    entity_id: &str,
) -> Result<Vec<ProviderId>, ModelError> {
    sqlx::query_as!(
        ProviderId,
        "SELECT id AS \"id!: String\", \
                entity_type AS \"entity_type!: String\", \
                entity_id AS \"entity_id!: String\", \
                provider AS \"provider!: String\", \
                provider_key AS \"provider_key!: String\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM provider_ids WHERE entity_type = ?1 AND entity_id = ?2 \
         ORDER BY provider, provider_key",
        entity_type.as_str(),
        entity_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Remove every provider-id row for an entity — the cleanup invariant for this
/// table, which has no SQL FK. Called by the WriteActor's delete handlers.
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

/// Typed-id → string converters; the registry stores a plain string because the
/// column is polymorphic.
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
