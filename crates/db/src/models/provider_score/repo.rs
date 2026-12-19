//! Provider score repository: reads over the pool, writes via the WriteActor.

use crate::models::error::ModelError;
use crate::models::provider_score::model::{ProviderScore, ScoreEntity, ScoreMetric};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use sqlx::SqlitePool;

/// Every score row for one entity, ordered by metric then provider so the detail
/// page renders a stable source list.
pub async fn find_for_entity(
    pool: &SqlitePool,
    entity: ScoreEntity,
    entity_id: &str,
) -> Result<Vec<ProviderScore>, ModelError> {
    let rows = sqlx::query_as!(
        ProviderScoreRow,
        "SELECT id AS \"id!: String\", \
                entity_type AS \"entity_type!: String\", \
                entity_id AS \"entity_id!: String\", \
                provider AS \"provider!: String\", \
                metric AS \"metric!: String\", \
                value AS \"value!: f64\", \
                scale_min AS \"scale_min!: f64\", \
                scale_max AS \"scale_max!: f64\", \
                sample_size AS \"sample_size?: i64\", \
                normalized AS \"normalized!: f64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM provider_scores \
         WHERE entity_type = ?1 AND entity_id = ?2 \
         ORDER BY metric, provider",
        entity.as_str(),
        entity_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rows.into_iter().map(ProviderScore::try_from).collect()
}

/// Remove every score row for an entity — the cleanup invariant for this table,
/// which has no SQL FK. Called by the WriteActor delete handlers.
pub async fn delete_for_entity(
    write_actor: &WriteActorHandle,
    entity: ScoreEntity,
    entity_id: &str,
) -> Result<(), ModelError> {
    write_actor
        .delete(
            WritePriority::High,
            TableName::ProviderScores,
            vec!["entity_type", "entity_id"],
            vec![SqlValue::text(entity.as_str()), SqlValue::text(entity_id)],
        )
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct ProviderScoreRow {
    id: String,
    entity_type: String,
    entity_id: String,
    provider: String,
    metric: String,
    value: f64,
    scale_min: f64,
    scale_max: f64,
    sample_size: Option<i64>,
    normalized: f64,
    updated_at: i64,
}

impl TryFrom<ProviderScoreRow> for ProviderScore {
    type Error = ModelError;

    fn try_from(row: ProviderScoreRow) -> Result<Self, Self::Error> {
        let entity = ScoreEntity::parse(&row.entity_type).ok_or(ModelError::InvalidModel(
            "provider_scores.entity_type is unknown",
        ))?;
        let metric = ScoreMetric::parse(&row.metric).ok_or(ModelError::InvalidModel(
            "provider_scores.metric is unknown",
        ))?;
        Ok(ProviderScore {
            id: row.id,
            entity,
            entity_id: row.entity_id,
            provider: row.provider,
            metric,
            value: row.value,
            scale_min: row.scale_min,
            scale_max: row.scale_max,
            sample_size: row.sample_size,
            normalized: row.normalized,
            updated_at: row.updated_at,
        })
    }
}
