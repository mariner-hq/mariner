use super::model::{AnalysisStatus, AttemptCountOp, MarkerAnalysis};
use crate::models::error::ModelError;
use crate::write_actor::WriteActorHandle;
use crate::{SeasonId, ShowId};
use sqlx::SqlitePool;

/// One (show, season) row for the status route: failed analyses with the titles
/// that make the failure actionable for an admin.
#[derive(Debug, Clone)]
pub struct FailedAnalysisRow {
    pub show_id: crate::ShowId,
    pub season_id: SeasonId,
    pub show_title: String,
    pub season_number: Option<i64>,
    pub episode_count: i64,
    pub attempt_count: i64,
    pub last_error: Option<String>,
    pub analyzed_at: Option<i64>,
}

/// Failed analysis rows of a TV library, newest first.
pub async fn find_failed_by_library_id(
    pool: &SqlitePool,
    library_id: crate::LibraryId,
    page: mariner_types::PageWindow,
) -> Result<Vec<FailedAnalysisRow>, ModelError> {
    let limit = page.fetch_limit();
    let offset = page.offset();
    sqlx::query_as!(
        FailedAnalysisRow,
        "SELECT ma.show_id AS \"show_id!: ShowId\", \
                ma.season_id AS \"season_id!: SeasonId\", \
                ts.title AS \"show_title!: String\", \
                tse.season_number AS \"season_number?: i64\", \
                ma.episode_count AS \"episode_count!: i64\", \
                ma.attempt_count AS \"attempt_count!: i64\", \
                ma.last_error AS \"last_error?: String\", \
                ma.analyzed_at AS \"analyzed_at?: i64\" \
         FROM marker_analysis ma \
         JOIN tv_seasons tse ON tse.id = ma.season_id \
         JOIN tv_shows ts ON ts.id = ma.show_id \
         WHERE ma.status = 'failed' \
           AND ts.library_id = ?1 \
         ORDER BY ma.updated_at DESC, ma.show_id ASC, ma.season_id ASC LIMIT ?2 OFFSET ?3",
        library_id,
        limit,
        offset
    )
    .fetch_all(pool)
    .await
    .map_err(ModelError::from)
}

/// Absence is the "never analyzed" state — the enqueue predicate's starting
/// point.
pub async fn find_by_season(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Option<MarkerAnalysis>, ModelError> {
    sqlx::query_as!(
        MarkerAnalysis,
        "SELECT show_id AS \"show_id!: ShowId\", \
                season_id AS \"season_id!: SeasonId\", \
                status AS \"status!: AnalysisStatus\", \
                episode_set_hash AS \"episode_set_hash!: String\", \
                episode_count AS \"episode_count!: i64\", \
                algorithm_version AS \"algorithm_version!: i64\", \
                intro_found AS \"intro_found?: bool\", \
                credits_found AS \"credits_found?: bool\", \
                last_error AS \"last_error?: String\", \
                attempt_count AS \"attempt_count!: i64\", \
                analyzed_at AS \"analyzed_at?: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
             FROM marker_analysis WHERE season_id = ?1",
        season_id
    )
    .fetch_optional(pool)
    .await
    .map_err(ModelError::from)
}

/// Mark a season as enqueued (`pending`), written when a task is accepted so a
/// crash leaves a durable `pending` row that the next trigger re-enqueues (the DB
/// is the queue). `attempt` decides the stored count: a fresh run (new evidence
/// or admin force) resets it, while a re-enqueue of unchanged evidence preserves
/// it so the ceiling engages.
pub async fn mark_pending(
    write_actor: &WriteActorHandle,
    show_id: &crate::ShowId,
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
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}

/// Record a failed attempt: bump `attempt_count`, set `last_error` and
/// `analyzed_at` (the backoff anchor) — never conflated with "nothing found".
pub async fn mark_failed(
    write_actor: &WriteActorHandle,
    show_id: &crate::ShowId,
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
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)?;
    Ok(())
}
