//! Bulk scan probe job: one persisted job per scan run pages the durable
//! pending set and probes candidates under the shared concurrency limit.
//!
//! Kept out of `probe.rs`: the per-item service stays small, while
//! this module owns the scan-run scheduling, paging, progress and recovery.

use super::*;
use crate::ProgressUnit;
use crate::services::JobProgressUpdate;
use tokio::task::JoinSet;

/// Pending candidates fetched per database page by the bulk scan job. Keeps
/// memory bounded and lets cancellation land promptly between pages.
const PROBE_SCAN_PAGE_SIZE: i64 = 100;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct ProbeScanJobConfig {
    library_id: String,
    generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    total: u64,
}

impl ProbeService {
    fn candidate_filter(
        &self,
        library_id: &LibraryId,
        now: i64,
    ) -> models::media_item::ProbeCandidateFilter {
        models::media_item::ProbeCandidateFilter {
            library_id: library_id.clone(),
            probe_version: mariner_types::PROBE_VERSION,
            now,
            max_attempts: crate::services::probe_state::PROBE_MAX_ATTEMPTS,
            backoff_base_seconds: crate::services::probe_state::PROBE_BACKOFF_BASE_SECONDS,
            backoff_cap_seconds: crate::services::probe_state::PROBE_BACKOFF_CAP_SECONDS,
        }
    }

    /// Count the scan's pending probe candidates after the retry budget. Uses the
    /// same filtered predicate as the bulk job's page query so progress totals
    /// match the rows actually visited.
    pub async fn scan_candidate_count(
        &self,
        library_id: &LibraryId,
    ) -> Result<usize, models::ModelError> {
        let now = crate::util::now_secs().unwrap_or(i64::MAX);
        let count = models::media_item::count_probe_needing_by_library_id(
            &self.pool,
            &self.candidate_filter(library_id, now),
        )
        .await?;
        Ok(usize::try_from(count.max(0)).unwrap_or(usize::MAX))
    }

    async fn probe_candidates_page(
        &self,
        library_id: &LibraryId,
        after: Option<(&str, &str)>,
        now: i64,
    ) -> Result<Vec<models::media_item::MediaItem>, models::ModelError> {
        models::media_item::find_probe_needing_page_by_library_id(
            &self.pool,
            &self.candidate_filter(library_id, now),
            after,
            PROBE_SCAN_PAGE_SIZE,
        )
        .await
    }

    /// Schedule the scan's single bulk probe job. Accounting is registered before
    /// the queue insert publishes the job so the dispatcher cannot claim and finish
    /// it before the feeding path counts it. Returns 1 when a job was created, 0
    /// when nothing was accepted (cancelled, full queue, or coalesced).
    pub async fn enqueue_scan_run(&self, library_id: &LibraryId, total: usize) -> usize {
        let Some(queue) = self.queue.get() else {
            return 0;
        };
        let c = probe_counters_for(&self.counters, library_id);
        if c.cancel_requested.load(Ordering::Relaxed) || !c.run_active.load(Ordering::Relaxed) {
            return 0;
        }
        let generation = c.generation.load(Ordering::Relaxed);
        let prev_pending = c.pending_jobs.fetch_add(1, Ordering::Relaxed);
        let prev_total = c.enqueued_total.swap(total as u64, Ordering::Relaxed);
        let rollback = || {
            c.pending_jobs.store(prev_pending, Ordering::Relaxed);
            c.enqueued_total.store(prev_total, Ordering::Relaxed);
        };
        let config = match serde_json::to_value(ProbeScanJobConfig {
            library_id: library_id.to_string(),
            generation,
            origin: Some(SCAN_ORIGIN.to_owned()),
            total: total as u64,
        }) {
            Ok(value) => value,
            Err(error) => {
                rollback();
                tracing::warn!(%library_id, error = %error, "probe scan job config encode failed");
                return 0;
            }
        };
        let request = EnqueueRequest::new(SCAN_JOB_KIND)
            .subject(Some(library_id.to_string()))
            .config(config)
            .dedupe_key(Some(format!("{SCAN_JOB_KIND}:{library_id}:{generation}")));
        match queue.enqueue(request).await {
            Ok(outcome) if outcome.is_created() => {
                let job_id = outcome.job().id.clone();
                if c.cancel_requested.load(Ordering::Relaxed) {
                    // A cancel raced the insert before the job was visible; cancel
                    // the row now so it cannot probe after the run was cancelled.
                    match queue.cancel(&job_id, None, true).await {
                        Ok(job) if job.status == crate::JobStatus::Cancelled => {
                            let _ = c.pending_jobs.try_update(
                                Ordering::Relaxed,
                                Ordering::Relaxed,
                                |v| Some(v.saturating_sub(1)),
                            );
                        }
                        Ok(_) => {}
                        Err(error) => {
                            tracing::warn!(
                                %library_id,
                                job_id = %job_id,
                                error = %error,
                                "failed to cancel raced probe scan job"
                            );
                        }
                    }
                }
                1
            }
            Ok(outcome) => {
                rollback();
                tracing::info!(
                    %library_id,
                    job_id = %outcome.job().id,
                    "probe scan coalesced with an active run"
                );
                0
            }
            Err(QueueError::Full) => {
                rollback();
                tracing::warn!(
                    %library_id,
                    items = total,
                    "probe scan skipped: job queue is full; candidates remain pending"
                );
                0
            }
            Err(error) => {
                rollback();
                tracing::warn!(%library_id, error = %error, "probe scan enqueue failed");
                0
            }
        }
    }

    /// Seal the scan feeding phase: no more work will be accepted for this run, so
    /// the run may finalize once accepted jobs drain (or immediately when nothing
    /// was accepted).
    pub async fn seal_run(&self, library_id: &LibraryId) {
        let c = probe_counters_for(&self.counters, library_id);
        c.feeding.store(false, Ordering::Relaxed);
        probe_maybe_finalize(&self.counters, library_id, &self.write_actor).await;
    }

    async fn write_probe_run_running(&self, library_id: &LibraryId, total: u64) {
        let (tx, rx) = oneshot::channel();
        let _ = self
            .write_actor
            .send_low(WriteCommand::GenericUpdate {
                table: TableName::Libraries,
                set_columns: vec!["probe_status", "probe_done", "probe_total", "probe_failed"],
                set_values: vec![
                    SqlValue::text("running"),
                    SqlValue::integer(0),
                    SqlValue::integer(total as i64),
                    SqlValue::integer(0),
                ],
                filter_columns: vec!["id"],
                filter_values: vec![SqlValue::text(library_id.as_str())],
                reply: tx,
            })
            .await;
        if let Ok(Err(error)) = rx.await {
            tracing::error!(%library_id, %error, "probe scan running status write failed");
        }
    }

    async fn publish_scan_progress(
        &self,
        ctx: &JobContext,
        library_id: &LibraryId,
        c: &ProbeCounters,
        done: u64,
        total: u64,
    ) {
        let probed = c.probed.load(Ordering::Relaxed);
        let already_fresh = c.already_fresh.load(Ordering::Relaxed);
        let failed = c.failed.load(Ordering::Relaxed);
        if let Some(bus) = &self.events {
            bus.publish(&ProbeBatchProgress {
                library_id: library_id.clone(),
                done,
                total,
                probed,
                already_fresh,
                failed,
            })
            .await;
        }
        ctx.progress
            .report(JobProgressUpdate {
                done: done as i64,
                total: Some(total as i64),
                unit: ProgressUnit::Items,
                rate: None,
            })
            .await;
    }

    /// Execute one queued bulk scan probe job: page pending candidates from the
    /// database and probe them under the shared concurrency limit. Resumes from the
    /// durable pending rows when recovered after restart.
    pub async fn run_scan_job(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let config: ProbeScanJobConfig = serde_json::from_value(ctx.config.clone())
            .map_err(|error| JobError::new(format!("invalid probe scan job config: {error}")))?;
        let library_id = LibraryId::parse_str(&config.library_id)
            .map_err(|error| JobError::new(format!("invalid probe scan library id: {error}")))?;
        let cancel = ctx.cancel.cancellation_token();
        let c = probe_counters_for(&self.counters, &library_id);
        let total: u64;
        if c.run_active.load(Ordering::Relaxed) {
            if c.generation.load(Ordering::Relaxed) != config.generation {
                return Ok(JobOutcome {
                    summary: Some("skipped: superseded by a newer scan".to_owned()),
                });
            }
            total = c.enqueued_total.load(Ordering::Relaxed);
        } else {
            // Recovered after restart or manually retried: rebuild from the durable
            // pending set instead of trusting process-local counters.
            let remaining = self
                .scan_candidate_count(&library_id)
                .await
                .map_err(|error| JobError::new(format!("count pending probes: {error}")))?;
            if remaining == 0 {
                // Everything was already settled before the crash; close the
                // library's probe status instead of leaving it stuck at 'running'.
                if let Ok(stored) =
                    models::library::find_by_id(&self.pool, library_id.clone()).await
                    && stored.probe_status == models::PipelineStatus::Running
                {
                    let (tx, rx) = oneshot::channel();
                    let _ = self
                        .write_actor
                        .send_low(WriteCommand::GenericUpdate {
                            table: TableName::Libraries,
                            set_columns: vec!["probe_status", "probe_done", "probe_failed"],
                            set_values: vec![
                                SqlValue::text("done"),
                                SqlValue::integer(stored.probe_total),
                                SqlValue::integer(stored.probe_failed),
                            ],
                            filter_columns: vec!["id", "probe_status"],
                            filter_values: vec![
                                SqlValue::text(library_id.as_str()),
                                SqlValue::text("running"),
                            ],
                            reply: tx,
                        })
                        .await;
                    if let Ok(Err(error)) = rx.await {
                        tracing::error!(%library_id, %error, "recovered probe terminal write failed");
                    }
                }
                return Ok(JobOutcome {
                    summary: Some("nothing pending".to_owned()),
                });
            }
            let remaining = remaining as u64;
            c.reset();
            c.generation.store(config.generation, Ordering::Relaxed);
            c.enqueued_total.store(remaining, Ordering::Relaxed);
            c.pending_jobs.store(1, Ordering::Relaxed);
            c.run_active.store(true, Ordering::Relaxed);
            total = remaining;
            self.write_probe_run_running(&library_id, remaining).await;
        }

        let mut after: Option<(String, String)> = None;
        let mut last_reported = 0u64;
        let mut outcome_error: Option<JobError> = None;
        loop {
            if cancel.is_cancelled() {
                break;
            }
            let now = crate::util::now_secs().unwrap_or(i64::MAX);
            let after_ref = after
                .as_ref()
                .map(|(path, id)| (path.as_str(), id.as_str()));
            let page = match self
                .probe_candidates_page(&library_id, after_ref, now)
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    outcome_error = Some(JobError::new(format!(
                        "load pending probe candidates: {error}"
                    )));
                    break;
                }
            };
            if page.is_empty() {
                break;
            }
            if let Some(last) = page.last() {
                after = Some((last.path.clone(), last.id.to_string()));
            }
            let mut set = JoinSet::new();
            for item in page {
                if cancel.is_cancelled() {
                    break;
                }
                let probe = self.clone();
                let cancel_task = cancel.clone();
                set.spawn(async move {
                    let input = ProbeInput {
                        library_id: item.library_id,
                        item_id: item.id,
                        path: item.path,
                        mtime: item.mtime,
                        size: item.size,
                    };
                    probe.probe_input(input, cancel_task).await
                });
            }
            while let Some(joined) = set.join_next().await {
                let processed = match joined {
                    Ok(ProbeOutcome::Probed) => {
                        c.probed.fetch_add(1, Ordering::Relaxed);
                        true
                    }
                    Ok(ProbeOutcome::AlreadyFresh) => {
                        c.already_fresh.fetch_add(1, Ordering::Relaxed);
                        true
                    }
                    Ok(ProbeOutcome::Failed(failure)) => {
                        c.failed.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(
                            item_id = %failure.item_id,
                            path = %failure.path,
                            error = %failure.reason,
                            "probe failed"
                        );
                        true
                    }
                    Ok(ProbeOutcome::Cancelled) => false,
                    Err(error) => {
                        c.failed.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(%library_id, %error, "probe scan task panicked");
                        true
                    }
                };
                if !processed {
                    continue;
                }
                let done = c.total_processed.fetch_add(1, Ordering::Relaxed) + 1;
                let interval = crate::util::progress_interval(done);
                if done.is_multiple_of(interval) || done >= total {
                    self.publish_scan_progress(&ctx, &library_id, &c, done, total)
                        .await;
                    last_reported = done;
                }
            }
        }
        let done = c.total_processed.load(Ordering::Relaxed);
        if done > last_reported {
            self.publish_scan_progress(&ctx, &library_id, &c, done, total)
                .await;
        }
        let cancelled = cancel.is_cancelled();
        if cancelled {
            c.cancel_requested.store(true, Ordering::Relaxed);
        } else if outcome_error.is_some() {
            // A systemic failure must not leave the library 'running'; remaining
            // candidates stay pending for the next scan.
            c.cancel_requested.store(true, Ordering::Relaxed);
        }
        finish_probe_job(&self.counters, &library_id, &self.write_actor).await;
        if let Some(error) = outcome_error {
            return Err(error);
        }
        let failed = c.failed.load(Ordering::Relaxed);
        let already_fresh = c.already_fresh.load(Ordering::Relaxed);
        let summary = if cancelled {
            format!("cancelled after {done}/{total} candidates")
        } else {
            format!(
                "{done}/{total} candidates probed ({failed} failed, {already_fresh} already fresh)"
            )
        };
        Ok(JobOutcome {
            summary: Some(summary),
        })
    }
}
