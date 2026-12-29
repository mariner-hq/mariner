//! Repository reads for `metadata_translations` (display-only localized fields).

use crate::models::error::ModelError;
use sqlx::SqlitePool;
use std::collections::{BTreeMap, HashMap};

/// `field -> language -> value` for one entity.
pub type TranslationMap = BTreeMap<String, BTreeMap<String, String>>;

/// All localized field values for one entity.
pub async fn find_for_entity(
    pool: &SqlitePool,
    entity_type: &str,
    entity_id: &str,
) -> Result<TranslationMap, ModelError> {
    let mut map = find_for_entities(pool, entity_type, &[entity_id.to_owned()]).await?;
    Ok(map.remove(entity_id).unwrap_or_default())
}

/// Batch read of localized values keyed by entity id. Entity types are passed
/// by the caller so one query covers a single table slice.
pub async fn find_for_entities(
    pool: &SqlitePool,
    entity_type: &str,
    entity_ids: &[String],
) -> Result<HashMap<String, TranslationMap>, ModelError> {
    if entity_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT entity_id, field, language, value FROM metadata_translations \
         WHERE entity_type = ",
    );
    builder.push_bind(entity_type);
    builder.push(" AND entity_id IN (");
    let mut separated = builder.separated(", ");
    for id in entity_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");

    let rows: Vec<(String, String, String, String)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let mut result: HashMap<String, TranslationMap> = HashMap::new();
    for (entity_id, field, language, value) in rows {
        result
            .entry(entity_id)
            .or_default()
            .entry(field)
            .or_default()
            .insert(language, value);
    }
    Ok(result)
}

/// Batch read of localized values across entity types (UUID entity ids are
/// globally unique, so callers that hold a mixed movie/episode id list can use
/// this directly).
pub async fn find_for_any_ids<'a>(
    pool: impl sqlx::Executor<'a, Database = sqlx::Sqlite>,
    entity_ids: &[String],
) -> Result<HashMap<String, TranslationMap>, ModelError> {
    if entity_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut builder = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT entity_id, field, language, value FROM metadata_translations WHERE entity_id IN (",
    );
    let mut separated = builder.separated(", ");
    for id in entity_ids {
        separated.push_bind(id.clone());
    }
    separated.push_unseparated(")");
    let rows: Vec<(String, String, String, String)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    let mut result: HashMap<String, TranslationMap> = HashMap::new();
    for (entity_id, field, language, value) in rows {
        result
            .entry(entity_id)
            .or_default()
            .entry(field)
            .or_default()
            .insert(language, value);
    }
    Ok(result)
}

/// Pick the effective display value for one field from a translation map:
/// viewer language first, then English, then `None`.
pub fn localized_value<'a>(
    translations: &'a TranslationMap,
    field: &str,
    locale: &str,
) -> Option<&'a str> {
    let values = translations.get(field)?;
    values
        .get(locale)
        .or_else(|| {
            let base = locale.split(['-', '_']).next().unwrap_or(locale);
            values.get(base)
        })
        .or_else(|| values.get("en"))
        .map(String::as_str)
}
