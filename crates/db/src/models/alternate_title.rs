//! Repository helpers for `alternate_titles` (search/display sidecar titles).

use crate::models::error::ModelError;
use sqlx::SqlitePool;

/// One stored alternate title row.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct AlternateTitle {
    pub entity_type: String,
    pub entity_id: String,
    pub source: String,
    pub language: String,
    pub title: String,
    pub normalized_title: String,
}

/// All alternate titles for one entity (excluding derived transliterations) —
/// additive API exposure and tests.
pub async fn find_for_entity(
    pool: &SqlitePool,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<AlternateTitle>, ModelError> {
    sqlx::query_as!(
        AlternateTitle,
        "SELECT entity_type AS \"entity_type!: String\", \
                entity_id AS \"entity_id!: String\", \
                source AS \"source!: String\", \
                language AS \"language!: String\", \
                title AS \"title!: String\", \
                normalized_title AS \"normalized_title!: String\" \
         FROM alternate_titles \
         WHERE entity_type = ?1 AND entity_id = ?2 AND source NOT LIKE '%:transliteration' \
         ORDER BY language, title",
        entity_type,
        entity_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Batch normalized-title lookup used by matching tests/tools.
pub async fn find_normalized_for_entity(
    pool: &SqlitePool,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<String>, ModelError> {
    sqlx::query_scalar!(
        "SELECT normalized_title AS \"normalized_title!: String\" FROM alternate_titles \
         WHERE entity_type = ?1 AND entity_id = ?2 AND title <> ''",
        entity_type,
        entity_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
