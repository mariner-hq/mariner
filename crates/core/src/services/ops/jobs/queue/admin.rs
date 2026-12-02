//! Producer and admin surface: enqueue, list, detail, cancel, retry.
//!
//! It shares the engine state through
//! `pub(super)` fields and never touches the dispatcher.

use super::engine::{EnqueueOutcome, EnqueueRequest, MAX_QUEUED_JOBS, QueueError, QueueService};
use super::notify;
use crate::{JobId, JobStatus, UserId, WaitingReason};
use mariner_db::models::job::{self, Job as JobRow, JobFilter, JobRun, NewJob};

/// Aggregate queue state for the admin header.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueueSummary {
    pub queued: i64,
    pub waiting: i64,
    pub running: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub cancelled: i64,
    pub total: i64,
    pub kinds: Vec<String>,
}

impl QueueService {
    // ------------------------------------------------------------------
    // Producer surface
    // ------------------------------------------------------------------

    /// Enqueue one-off work. Coalesces on `dedupe_key` while a job is active.
    pub async fn enqueue(&self, request: EnqueueRequest) -> Result<EnqueueOutcome, QueueError> {
        let executor = self
            .registry
            .get(&request.kind)
            .ok_or_else(|| QueueError::UnknownKind(request.kind.clone()))?;
        let policy = executor
            .queue_policy()
            .ok_or_else(|| QueueError::NotQueueable(request.kind.clone()))?;
        if !request.config.is_object() {
            return Err(QueueError::InvalidPayload);
        }
        if executor.requires_subject() && request.subject.is_none() {
            return Err(QueueError::InvalidPayload);
        }
        let wa = self.wa()?;

        if let Some(key) = request.dedupe_key.as_deref()
            && let Some(existing) = job::find_active_by_dedupe_key(&self.pool, key).await?
        {
            // Coalescing is owner-scoped: never hand one account another
            // account's job row.
            if existing.owner_user_id != request.owner_user_id {
                return Err(QueueError::OwnerMismatch);
            }
            return Ok(EnqueueOutcome::Existing(existing));
        }

        let queued = job::queued_stats(&self.pool).await?.queued;
        if queued + self.running_count() as i64 >= MAX_QUEUED_JOBS {
            return Err(QueueError::Full);
        }

        let now = Self::now();
        let new = NewJob {
            id: JobId::new(),
            kind: request.kind.clone(),
            subject: request.subject,
            config: request.config.to_string(),
            priority: request.priority_override.unwrap_or(policy.priority),
            available_at: now,
            max_attempts: policy.max_attempts,
            max_interruptions: policy.max_interruptions,
            dedupe_key: request.dedupe_key,
            owner_user_id: request.owner_user_id,
            created_at: now,
        };
        let job = match job::insert(wa, &new).await {
            Ok(job) => job,
            // A racing enqueue won the dedupe key — return its job.
            Err(error) => {
                if let Some(key) = new.dedupe_key.as_deref()
                    && let Some(existing) = job::find_active_by_dedupe_key(&self.pool, key).await?
                {
                    if existing.owner_user_id == new.owner_user_id {
                        return Ok(EnqueueOutcome::Existing(existing));
                    }
                    return Err(QueueError::OwnerMismatch);
                }
                return Err(error.into());
            }
        };

        let is_parked = self
            .parked
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(job.kind.as_str());
        let mut event = notify::from_row(&job);
        if is_parked {
            let reason = WaitingReason::PlaybackActive;
            if job::set_waiting_reason(wa, &job.id, Some(reason), now)
                .await
                .unwrap_or(false)
            {
                event.waiting_reason = Some(reason);
            }
        }
        self.refresh_signal().await;
        self.notify.notify_one();
        self.emit_job_updated(event).await;
        Ok(EnqueueOutcome::Created(job))
    }

    // ------------------------------------------------------------------
    // Admin/read surface
    // ------------------------------------------------------------------

    pub async fn list(
        &self,
        filter: JobFilter,
    ) -> Result<(Vec<mariner_db::models::JobListRow>, i64), QueueError> {
        let rows = job::list(&self.pool, &filter).await?;
        let total = job::count(&self.pool, &filter).await?;
        Ok((rows, total))
    }

    /// Aggregate counts for the queue header (one grouped query + one waiting
    /// count + the kinds present). Kept separate from `list` so the UI can show
    /// live totals while the table is filtered or paginated.
    pub async fn summary(&self) -> Result<QueueSummary, QueueError> {
        let mut summary = QueueSummary::default();
        for (status, count) in job::count_by_status(&self.pool).await? {
            match crate::JobStatus::parse(&status) {
                Some(crate::JobStatus::Queued) => summary.queued = count,
                Some(crate::JobStatus::Running) => summary.running = count,
                Some(crate::JobStatus::Succeeded) => summary.succeeded = count,
                Some(crate::JobStatus::Failed) => summary.failed = count,
                Some(crate::JobStatus::Cancelled) => summary.cancelled = count,
                None => {}
            }
            summary.total += count;
        }
        summary.waiting = job::count_waiting(&self.pool).await?;
        summary.kinds = job::distinct_kinds(&self.pool).await?;
        Ok(summary)
    }

    pub async fn get(&self, id: &JobId) -> Result<JobRow, QueueError> {
        job::find_by_id(&self.pool, id)
            .await?
            .ok_or_else(|| QueueError::NotFound(id.to_string()))
    }

    /// Detail with the owner's name (admin detail/cancel/retry responses).
    pub async fn get_with_owner(
        &self,
        id: &JobId,
    ) -> Result<mariner_db::models::JobListRow, QueueError> {
        job::find_by_id_with_owner(&self.pool, id)
            .await?
            .ok_or_else(|| QueueError::NotFound(id.to_string()))
    }

    pub async fn runs(&self, id: &JobId, limit: i64) -> Result<Vec<JobRun>, QueueError> {
        Ok(job::recent_runs(&self.pool, id, limit).await?)
    }

    /// Cancel a job: queued jobs transition immediately; running jobs are asked
    /// to stop and the handler records the verdict. Terminal jobs are returned
    /// unchanged (idempotent).
    pub async fn cancel(
        &self,
        id: &JobId,
        viewer: Option<&UserId>,
        is_admin: bool,
    ) -> Result<JobRow, QueueError> {
        // Read first: a missing job is a 404 even on a misconfigured writer.
        let current = self.get(id).await?;
        if let Some(viewer) = viewer
            && !is_admin
            && current.owner_user_id.as_ref() != Some(viewer)
        {
            return Err(QueueError::NotFound(id.to_string()));
        }
        let wa = self.wa()?;
        let now = Self::now();
        match current.status {
            JobStatus::Queued => {
                if !job::cancel_queued(wa, id, now).await? {
                    // It was claimed between our read and the guarded write.
                    job::request_cancel(wa, id, now).await?;
                    self.cancel_running_token(id);
                }
            }
            JobStatus::Running => {
                job::request_cancel(wa, id, now).await?;
                self.cancel_running_token(id);
            }
            JobStatus::Succeeded | JobStatus::Failed | JobStatus::Cancelled => {}
        }
        let updated = self.get(id).await?;
        self.refresh_signal().await;
        // A terminal job is left unchanged; a meaningful cancel request (and
        // the resulting status transition) is announced either way.
        if current.status.is_active() {
            self.emit_job_updated(notify::from_row(&updated)).await;
        }
        Ok(updated)
    }

    /// Retry a failed/cancelled job in place: same row, fresh budgets, history
    /// preserved in `job_runs`.
    pub async fn retry(
        &self,
        id: &JobId,
        viewer: Option<&UserId>,
        is_admin: bool,
    ) -> Result<JobRow, QueueError> {
        let current = self.get(id).await?;
        if let Some(viewer) = viewer
            && !is_admin
            && current.owner_user_id.as_ref() != Some(viewer)
        {
            return Err(QueueError::NotFound(id.to_string()));
        }
        let queueable = self
            .registry
            .get(&current.kind)
            .is_some_and(|executor| executor.queue_policy().is_some());
        if !queueable {
            return Err(QueueError::NotQueueable(current.kind.clone()));
        }
        let wa = self.wa()?;
        if !matches!(current.status, JobStatus::Failed | JobStatus::Cancelled) {
            return Err(QueueError::NotRetryable(current.status));
        }
        if !job::reset_for_retry(&self.pool, wa, id, Self::now()).await? {
            // Lost a race with another transition — report the current state.
            return Err(QueueError::NotRetryable(self.get(id).await?.status));
        }
        let updated = self.get(id).await?;
        self.refresh_signal().await;
        self.notify.notify_one();
        self.emit_job_updated(notify::from_row(&updated)).await;
        Ok(updated)
    }

    /// Cancel the in-memory token for a running job, when this process owns it.
    fn cancel_running_token(&self, id: &JobId) {
        let token = self
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(id)
            .map(|entry| entry.cancel.clone());
        if let Some(token) = token {
            token.cancel();
        }
    }
}
