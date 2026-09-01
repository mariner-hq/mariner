use super::model::{AttemptCountOp, MarkerAnalysis};
use crate::domain::SeasonId;
use crate::models::error::ModelError;
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

/// One (show, season) row for the 2B status route: failed analyses with the
/// names needed to make the failure actionable for an admin.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct FailedAnalysisRow {
    pub show_id: crate::domain::ShowId,
    pub season_id: SeasonId,
    pub show_name: Option<String>,
    pub season_number: Option<i64>,
    pub episode_count: i64,
    pub attempt_count: i64,
    pub last_error: Option<String>,
    pub analyzed_at: Option<i64>,
}

/// Failed analysis rows of a TV library, newest first — the status route's
/// "failed counts per show/season" (plan B.3.3).
pub async fn find_failed_by_library_id(
    pool: &SqlitePool,
    library_id: crate::domain::LibraryId,
) -> Result<Vec<FailedAnalysisRow>, ModelError> {
    sqlx::query_as::<_, FailedAnalysisRow>(
        "SELECT ma.show_id, ma.season_id, \
                ts.name AS show_name, \
                tse.season_number, \
                ma.episode_count, ma.attempt_count, ma.last_error, ma.analyzed_at \
             FROM marker_analysis ma \
             JOIN tv_seasons tse ON tse.id = ma.season_id \
             JOIN tv_shows ts ON ts.id = ma.show_id \
             WHERE ma.status = 'failed' \
               AND ts.library_id = ?1 \
             ORDER BY ma.updated_at DESC",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Find the analysis row for a season, if any. Absence is the "never
/// analyzed" state (D-7) — the enqueue predicate's starting point.
pub async fn find_by_season(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Option<MarkerAnalysis>, ModelError> {
    sqlx::query_as::<_, MarkerAnalysis>(
        "SELECT show_id, season_id, status, episode_set_hash, episode_count, \
                algorithm_version, intro_found, credits_found, last_error, \
                attempt_count, analyzed_at, created_at, updated_at \
             FROM marker_analysis WHERE season_id = ?1",
    )
    .bind(season_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Mark a season as enqueued (`pending`) — written when a task is accepted
/// by the worker pool so a crash leaves a durable `pending` row the next
/// trigger re-enqueues (D-7 DB-as-queue). `attempt` decides how the stored
/// `attempt_count` is treated: a fresh run (new evidence / admin force)
/// resets it; a re-enqueue of an unchanged-evidence `failed`/`pending` row
/// (due retry / crash recovery) must preserve it so the ceiling engages.
pub async fn mark_pending(
    write_actor: &WriteActorHandle,
    show_id: &crate::domain::ShowId,
    season_id: SeasonId,
    episode_count: i64,
    episode_set_hash: String,
    algorithm_version: i64,
    attempt: AttemptCountOp,
) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    write_actor
        .send_low(crate::write_actor::WriteCommand::UpsertMarkerAnalysis {
            show_id: show_id.clone(),
            season_id,
            status: super::model::AnalysisStatus::Pending,
            episode_set_hash,
            episode_count,
            algorithm_version,
            intro_found: false,
            credits_found: false,
            last_error: None,
            analyzed_at: None,
            attempt_count: attempt,
            now,
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}

/// Record a failed attempt: bump `attempt_count`, set `last_error` and
/// `analyzed_at` (backoff anchor) — never conflated with "nothing found".
pub async fn mark_failed(
    write_actor: &WriteActorHandle,
    show_id: &crate::domain::ShowId,
    season_id: SeasonId,
    episode_set_hash: String,
    algorithm_version: i64,
    episode_count: i64,
    last_error: String,
) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    write_actor
        .send_low(crate::write_actor::WriteCommand::UpsertMarkerAnalysis {
            show_id: show_id.clone(),
            season_id,
            status: super::model::AnalysisStatus::Failed,
            episode_set_hash,
            episode_count,
            algorithm_version,
            intro_found: false,
            credits_found: false,
            last_error: Some(last_error),
            analyzed_at: Some(now),
            // The actor bumps the stored attempt_count itself — never resets a
            // ceiling by passing a stale count.
            attempt_count: AttemptCountOp::Bump,
            now,
            reply: tx,
        })
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
