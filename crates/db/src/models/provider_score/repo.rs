//! Provider score repository — reads over the pool, writes via the WriteActor
//! (repository pattern; writes via the WriteActor).

use crate::models::error::ModelError;
use crate::models::provider_score::model::{
    validate_score, NewProviderScore, ProviderScore, ScoreEntity, ScoreMetric,
};
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::ProviderScoreRowId;
use sqlx::SqlitePool;

/// Insert or replace many score rows through the WriteActor.
///
/// Conflict is on `(entity_type, entity_id, provider, metric)`; a re-enrichment
/// overwrites the native value, scale, sample size, and normalized value.
pub async fn upsert_many(
    write_actor: &WriteActorHandle,
    scores: &[NewProviderScore],
) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;
    for score in scores {
        validate_score(score)?;
        write_actor
            .upsert(
                WritePriority::Low,
                TableName::ProviderScores,
                vec![
                    "id",
                    "entity_type",
                    "entity_id",
                    "provider",
                    "metric",
                    "value",
                    "scale_min",
                    "scale_max",
                    "sample_size",
                    "normalized",
                    "updated_at",
                ],
                vec![
                    SqlValue::text(ProviderScoreRowId::new().to_string()),
                    SqlValue::text(score.entity.as_str()),
                    SqlValue::text(score.entity_id.clone()),
                    // Provider sources are normalized to lowercase at the
                    // registry boundary, mirroring provider_ids.
                    SqlValue::text(score.provider.to_ascii_lowercase()),
                    SqlValue::text(score.metric.as_str()),
                    SqlValue::real(score.value),
                    SqlValue::real(score.scale_min),
                    SqlValue::real(score.scale_max),
                    SqlValue::opt_integer(score.sample_size),
                    SqlValue::real(score.normalized()),
                    SqlValue::integer(now),
                ],
                vec!["entity_type", "entity_id", "provider", "metric"],
                vec![
                    "value",
                    "scale_min",
                    "scale_max",
                    "sample_size",
                    "normalized",
                    "updated_at",
                ],
            )
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    }
    Ok(())
}

/// Every score row for one entity, ordered so the detail page renders a stable
/// source list.
pub async fn find_for_entity(
    pool: &SqlitePool,
    entity: ScoreEntity,
    entity_id: &str,
) -> Result<Vec<ProviderScore>, ModelError> {
    let rows = sqlx::query_as::<_, ProviderScoreRow>(
        "SELECT id, entity_type, entity_id, provider, metric, value, scale_min, \
                scale_max, sample_size, normalized, updated_at \
         FROM provider_scores \
         WHERE entity_type = ?1 AND entity_id = ?2 \
         ORDER BY metric, provider",
    )
    .bind(entity.as_str())
    .bind(entity_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rows.into_iter().map(ProviderScore::try_from).collect()
}

/// Remove every score row for an entity. Called by the WriteActor delete
/// handlers alongside `provider_id::delete_for_entity` — the polymorphic
/// cleanup invariant for `provider_scores` (it has no SQL FK).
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

/// Raw row shape decoded from `provider_scores`.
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
