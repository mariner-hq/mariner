//! Repository reads for `person_translations` (display-only localized names).

use crate::models::error::ModelError;
use crate::models::metadata_translation::TranslationMap;
use sqlx::SqlitePool;
use std::collections::HashMap;

/// Batch read localized person name maps keyed by person id.
pub async fn find_for_persons(
    pool: &SqlitePool,
    person_ids: &[String],
) -> Result<HashMap<String, TranslationMap>, ModelError> {
    if person_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT person_id, field, language, value FROM person_translations WHERE person_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in person_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");
    let rows: Vec<(String, String, String, String)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let mut result: HashMap<String, TranslationMap> = HashMap::new();
    for (person_id, field, language, value) in rows {
        result
            .entry(person_id)
            .or_default()
            .entry(field)
            .or_default()
            .insert(language, value);
    }
    Ok(result)
}
