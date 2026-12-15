use super::*;
use crate::models::metadata_refresh_state::RefreshEntityType;

const REFRESH_BACKOFF_BASE_SECONDS: i64 = 3600;
const REFRESH_BACKOFF_MAX_EXPONENT: u32 = 4;

pub(super) struct MetadataRefreshFailureWrite<'a> {
    pub entity_type: RefreshEntityType,
    pub entity_id: &'a str,
    pub provider: &'a str,
    pub provider_key: &'a str,
    pub error: &'a str,
    pub now: i64,
}

impl WriteActor {
    pub(super) async fn execute_record_metadata_refresh_success(
        &mut self,
        entity_type: RefreshEntityType,
        entity_id: &str,
        provider: &str,
        provider_key: &str,
        now: i64,
    ) -> Result<u64, WriteError> {
        let r = sqlx::query(
            "INSERT INTO metadata_refresh_state \
                 (entity_type, entity_id, provider, provider_key, last_success_at, \
                  last_attempt_at, attempt_count, last_error, next_attempt_at, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, 0, NULL, NULL, ?5, ?5) \
             ON CONFLICT(entity_type, entity_id) DO UPDATE SET \
                 provider = excluded.provider, \
                 provider_key = excluded.provider_key, \
                 last_success_at = excluded.last_success_at, \
                 last_attempt_at = excluded.last_attempt_at, \
                 attempt_count = 0, \
                 last_error = NULL, \
                 next_attempt_at = NULL, \
                 updated_at = excluded.updated_at",
        )
        .bind(entity_type)
        .bind(entity_id)
        .bind(provider)
        .bind(provider_key)
        .bind(now)
        .execute(&mut self.conn)
        .await?;
        Ok(r.rows_affected())
    }

    pub(super) async fn execute_record_metadata_refresh_failure(
        &mut self,
        request: MetadataRefreshFailureWrite<'_>,
    ) -> Result<u64, WriteError> {
        let MetadataRefreshFailureWrite {
            entity_type,
            entity_id,
            provider,
            provider_key,
            error,
            now,
        } = request;
        let existing: Option<(String, String, i64, Option<i64>)> = sqlx::query_as(
            "SELECT provider, provider_key, attempt_count, last_success_at \
             FROM metadata_refresh_state \
             WHERE entity_type = ?1 AND entity_id = ?2",
        )
        .bind(entity_type)
        .bind(entity_id)
        .fetch_optional(&mut self.conn)
        .await?;
        let same_target = existing
            .as_ref()
            .is_some_and(|(p, key, _, _)| p == provider && key == provider_key);
        let attempt_count = if same_target {
            existing
                .as_ref()
                .map(|(_, _, count, _)| *count)
                .unwrap_or(0)
                + 1
        } else {
            1
        };
        let exponent = attempt_count
            .saturating_sub(1)
            .clamp(0, i64::from(REFRESH_BACKOFF_MAX_EXPONENT)) as u32;
        let next_attempt_at =
            now.saturating_add(REFRESH_BACKOFF_BASE_SECONDS.saturating_mul(1_i64 << exponent));
        let preserved_success = if same_target {
            existing.and_then(|(_, _, _, last_success_at)| last_success_at)
        } else {
            None
        };
        let r = sqlx::query(
            "INSERT INTO metadata_refresh_state \
                 (entity_type, entity_id, provider, provider_key, last_success_at, \
                  last_attempt_at, attempt_count, last_error, next_attempt_at, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?6, ?6) \
             ON CONFLICT(entity_type, entity_id) DO UPDATE SET \
                 provider = excluded.provider, \
                 provider_key = excluded.provider_key, \
                 last_success_at = excluded.last_success_at, \
                 last_attempt_at = excluded.last_attempt_at, \
                 attempt_count = excluded.attempt_count, \
                 last_error = excluded.last_error, \
                 next_attempt_at = excluded.next_attempt_at, \
                 updated_at = excluded.updated_at",
        )
        .bind(entity_type)
        .bind(entity_id)
        .bind(provider)
        .bind(provider_key)
        .bind(preserved_success)
        .bind(now)
        .bind(attempt_count)
        .bind(error)
        .bind(next_attempt_at)
        .execute(&mut self.conn)
        .await?;
        Ok(r.rows_affected())
    }
}
