//! The write half of the cross-provider score registry: persist one provider's
//! rows, then recompute the entity's normalized `mariner_score` /
//! `mariner_popularity` from every row on record. The arithmetic lives in the
//! pure `provider_score` model; this module only writes, on the actor's
//! serialized connection.

use super::*;
use crate::models::provider_score::{
    NewProviderScore, ScoreEntity, ScoreMetric, ScoreSample, aggregate,
    scores_from_provider_metadata, validate_score,
};

impl WriteActor {
    /// Persist one provider's rows, then recompute the aggregates from every row
    /// on record; a provider with no name (NFO import) contributes nothing.
    pub(super) async fn persist_scores(
        &mut self,
        entity: ScoreEntity,
        entity_id: &str,
        metadata: &ProviderMetadata,
    ) -> Result<(), WriteError> {
        // A provider-less re-import writes no rows, but it still refreshes the
        // aggregate so it cannot leave a stale Mariner score behind.
        if !metadata.provider.trim().is_empty() {
            let rows = scores_from_provider_metadata(
                entity,
                entity_id,
                metadata.provider.as_str(),
                metadata.vote_average,
                metadata.vote_count,
                metadata.score,
            );
            if !rows.is_empty() {
                self.upsert_provider_scores(&rows).await?;
            }
        }
        self.refresh_mariner_scores(entity, entity_id).await
    }

    /// Conflict on (entity, provider, metric), as the registry's uniqueness
    /// requires.
    async fn upsert_provider_scores(
        &mut self,
        rows: &[NewProviderScore],
    ) -> Result<(), WriteError> {
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        for row in rows {
            validate_score(row).map_err(WriteError::Repository)?;
            sqlx::query(
                "INSERT INTO provider_scores \
                     (id, entity_type, entity_id, provider, metric, value, scale_min, \
                      scale_max, sample_size, normalized, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
                 ON CONFLICT(entity_type, entity_id, provider, metric) DO UPDATE SET \
                     value = excluded.value, scale_min = excluded.scale_min, \
                     scale_max = excluded.scale_max, sample_size = excluded.sample_size, \
                     normalized = excluded.normalized, updated_at = excluded.updated_at",
            )
            .bind(crate::ProviderScoreRowId::new().to_string())
            .bind(row.entity.as_str())
            .bind(&row.entity_id)
            .bind(row.provider.to_ascii_lowercase())
            .bind(row.metric.as_str())
            .bind(row.value)
            .bind(row.scale_min)
            .bind(row.scale_max)
            .bind(row.sample_size)
            .bind(row.normalized())
            .bind(now)
            .execute(&mut self.conn)
            .await?;
        }
        Ok(())
    }

    /// Recompute the aggregates from all persisted rows and write them onto the
    /// content row.
    async fn refresh_mariner_scores(
        &mut self,
        entity: ScoreEntity,
        entity_id: &str,
    ) -> Result<(), WriteError> {
        let rows: Vec<(f64, String, String, Option<i64>)> = sqlx::query_as(
            "SELECT normalized, metric, provider, sample_size FROM provider_scores \
             WHERE entity_type = ?1 AND entity_id = ?2",
        )
        .bind(entity.as_str())
        .bind(entity_id)
        .fetch_all(&mut self.conn)
        .await?;
        let samples: Vec<ScoreSample> = rows
            .into_iter()
            .filter_map(|(normalized, metric, provider, sample_size)| {
                Some(ScoreSample {
                    provider,
                    metric: ScoreMetric::parse(&metric)?,
                    normalized,
                    sample_size,
                })
            })
            .collect();
        let (score, popularity) = aggregate(&samples);
        match entity {
            ScoreEntity::Movie | ScoreEntity::Episode => {
                // Only write when the aggregate actually changes (`IS NOT` handles
                // NULLs), so a no-op refresh is free.
                sqlx::query(
                    "UPDATE media_metadata SET mariner_score = ?1, mariner_popularity = ?2 \
                     WHERE media_item_id = ?3 \
                       AND (mariner_score IS NOT ?1 OR mariner_popularity IS NOT ?2)",
                )
                .bind(score)
                .bind(popularity)
                .bind(entity_id)
                .execute(&mut self.conn)
                .await?;
            }
            ScoreEntity::Show => {
                sqlx::query(
                    "UPDATE tv_shows SET mariner_score = ?1, mariner_popularity = ?2 \
                     WHERE id = ?3 \
                       AND (mariner_score IS NOT ?1 OR mariner_popularity IS NOT ?2)",
                )
                .bind(score)
                .bind(popularity)
                .bind(entity_id)
                .execute(&mut self.conn)
                .await?;
            }
            // Seasons carry no aggregate column (nothing lists by season score).
            ScoreEntity::Season => {}
        }
        Ok(())
    }
}
