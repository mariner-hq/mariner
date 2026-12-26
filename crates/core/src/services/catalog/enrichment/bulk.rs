//! Bulk/async enrichment: the durable `enrich` job, its typed config, the
//! unified pending query, and the apply preview.
//!
//! The job is one row per request, not one row per target: a 10k-item backlog
//! is one progress stream and one cancellation token, and it never competes for
//! the queue's 1,000-active-job ceiling.

use super::*;
use crate::services::EnqueueRequest;
use crate::services::ops::jobs::{JobContext, JobError, JobOutcome, JobProgressUpdate};
use crate::{ItemId, JobId, LibraryId, ProgressUnit, ShowId, UserId};
use mariner_db::models::{
    PendingBucket, PendingKind, PendingMetadataFilter, PendingMetadataRow, pending_metadata,
};
use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// Stable catalog kind for on-demand metadata enrichment.
pub const JOB_KIND: &str = "enrich";

/// Explicit target list ceiling; larger sets use the server-side filter.
pub const MAX_BULK_TARGETS: usize = 1_000;

/// A preview is synchronous network work, so it gets a tighter bound.
pub const MAX_PREVIEW_TARGETS: usize = 100;

/// Preview fetches run concurrently; 16 keeps a 100-target batch inside the
/// long-running admin request deadline even when each provider call is slow.
const PREVIEW_CONCURRENCY: usize = 16;

/// How the job treats each target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnrichmentMode {
    /// Re-run provider matching and write only confident matches. Ambiguous
    /// rows stay flagged for review.
    Auto,
    /// Persist an explicit provider match chosen by the caller.
    Apply,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnrichmentTargetKind {
    Item,
    Show,
}

impl EnrichmentTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Item => "item",
            Self::Show => "show",
        }
    }
}

/// One explicit target. `provider`/`provider_id` are only valid in `apply` mode
/// and must come together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrichmentJobTarget {
    pub kind: EnrichmentTargetKind,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
}

/// Server-side pending filter, resolved when the job starts so it sees the
/// queue at execution time rather than at enqueue time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrichmentJobFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_id: Option<String>,
    /// `"movie"` or `"tv"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// `"missing"`, `"needs_review"`, `"fallback"` or `"unmatched"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<String>,
}

/// The persisted job payload. `targets` and `filter` are mutually exclusive;
/// `apply` requires explicit targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrichmentJobConfig {
    pub mode: EnrichmentMode,
    #[serde(default)]
    pub targets: Vec<EnrichmentJobTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<EnrichmentJobFilter>,
    /// Resolve and validate without writing. Only meaningful in `apply` mode.
    #[serde(default)]
    pub dry_run: bool,
}

/// One resolved preview row. Errors are per row so one bad id does not hide the
/// rest of the batch.
#[derive(Debug, Clone, PartialEq)]
pub struct EnrichmentPreviewRow {
    pub kind: EnrichmentTargetKind,
    pub id: String,
    pub provider: String,
    pub provider_id: String,
    pub title: Option<String>,
    pub year: Option<i64>,
    pub media_type: Option<String>,
    pub poster_url: Option<String>,
    pub error: Option<String>,
}

/// One page of the unified pending list.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingEnrichmentPage {
    pub total: i64,
    pub page: u64,
    pub limit: u64,
    pub rows: Vec<PendingMetadataRow>,
}

impl EnrichmentService {
    /// Enqueue one durable bulk/async enrichment job. The API calls this; the
    /// route never touches the queue directly.
    pub async fn enqueue_bulk(
        &self,
        config: EnrichmentJobConfig,
        owner: Option<UserId>,
    ) -> Result<JobId, EnrichmentError> {
        validate_config(&config)?;
        let queue = self
            .job_queue()
            .ok_or(EnrichmentError::QueueNotConfigured)?;
        let config_json = serde_json::to_value(&config)
            .map_err(|e| EnrichmentError::InvalidRequest(format!("cannot encode job: {e}")))?;
        let request = EnqueueRequest::new(JOB_KIND)
            .config(config_json.clone())
            .dedupe_key(Some(dedupe_key(&config_json)))
            .owner(owner);
        let outcome = queue.enqueue(request).await?;
        Ok(outcome.job().id.clone())
    }

    /// Async single-item enrichment: validate the id up front so a bad request
    /// is a 404, then enqueue one `auto` target.
    pub async fn enqueue_item_job(
        &self,
        item_id: ItemId,
        owner: Option<UserId>,
    ) -> Result<JobId, EnrichmentError> {
        media_item::find_with_library_by_id(self.pool(), item_id.clone()).await?;
        self.enqueue_bulk(
            EnrichmentJobConfig {
                mode: EnrichmentMode::Auto,
                targets: vec![EnrichmentJobTarget {
                    kind: EnrichmentTargetKind::Item,
                    id: item_id.to_string(),
                    provider: None,
                    provider_id: None,
                }],
                filter: None,
                dry_run: false,
            },
            owner,
        )
        .await
    }

    /// Async whole-show enrichment: validate the id up front, then enqueue one
    /// `auto` target.
    pub async fn enqueue_show_job(
        &self,
        show_id: ShowId,
        owner: Option<UserId>,
    ) -> Result<JobId, EnrichmentError> {
        tv_show::find_by_id(self.pool(), show_id.clone()).await?;
        self.enqueue_bulk(
            EnrichmentJobConfig {
                mode: EnrichmentMode::Auto,
                targets: vec![EnrichmentJobTarget {
                    kind: EnrichmentTargetKind::Show,
                    id: show_id.to_string(),
                    provider: None,
                    provider_id: None,
                }],
                filter: None,
                dry_run: false,
            },
            owner,
        )
        .await
    }

    /// Synchronous apply preview: fetch each target's provider entry and return
    /// what would be written, without touching the database.
    pub async fn preview_apply(
        &self,
        targets: &[EnrichmentJobTarget],
    ) -> Result<Vec<EnrichmentPreviewRow>, EnrichmentError> {
        if targets.len() > MAX_PREVIEW_TARGETS {
            return Err(EnrichmentError::InvalidRequest(format!(
                "preview accepts at most {MAX_PREVIEW_TARGETS} targets"
            )));
        }
        let mut rows = Vec::with_capacity(targets.len());
        for chunk in targets.chunks(PREVIEW_CONCURRENCY) {
            let chunk_rows = futures_util::future::join_all(
                chunk.iter().map(|target| self.preview_target(target)),
            )
            .await;
            rows.extend(chunk_rows);
        }
        Ok(rows)
    }

    /// One page of the unified pending list. `limit == 0` returns every row.
    pub async fn pending_page(
        &self,
        filter: PendingMetadataFilter,
        page: u64,
        limit: u64,
    ) -> Result<PendingEnrichmentPage, EnrichmentError> {
        let total = pending_metadata::count(self.pool(), &filter).await?;
        let limit_i = if limit == 0 { 0 } else { limit.min(200) as i64 };
        let offset = if limit == 0 {
            0
        } else {
            page.saturating_sub(1)
                .saturating_mul(limit)
                .min(i64::MAX as u64) as i64
        };
        let rows = pending_metadata::list(self.pool(), &filter, limit_i, offset).await?;
        Ok(PendingEnrichmentPage {
            total,
            page,
            limit,
            rows,
        })
    }

    /// Execute one queued `enrich` job.
    pub async fn run_bulk_job(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let config: EnrichmentJobConfig = serde_json::from_value(ctx.config.clone())
            .map_err(|e| JobError::new(format!("invalid enrichment job config: {e}")))?;
        validate_config(&config).map_err(|e| JobError::new(e.to_string()))?;

        let targets = match &config.filter {
            Some(filter) => self
                .pending_targets(filter)
                .await
                .map_err(|e| JobError::new(e.to_string()))?,
            None => config.targets.clone(),
        };
        let total = targets.len() as i64;
        if total == 0 {
            return Ok(JobOutcome {
                summary: Some("nothing pending".to_owned()),
            });
        }

        let mut done = 0i64;
        let mut failed = 0i64;
        let mut failed_targets: Vec<String> = Vec::new();
        for target in &targets {
            if ctx.is_cancelled() {
                break;
            }
            let result = match config.mode {
                EnrichmentMode::Auto => self.with_target_deadline(self.auto_target(target)).await,
                EnrichmentMode::Apply => self.apply_target(target, config.dry_run).await,
            };
            if let Err(e) = result {
                failed += 1;
                if failed_targets.len() < 20 {
                    failed_targets.push(format!("{}:{} ({e})", target.kind.as_str(), target.id));
                }
                tracing::warn!(
                    kind = target.kind.as_str(),
                    id = %target.id,
                    error = %e,
                    "bulk enrichment target failed"
                );
            }
            done += 1;
            ctx.progress
                .report(JobProgressUpdate {
                    done,
                    total: Some(total),
                    unit: ProgressUnit::Items,
                    rate: None,
                })
                .await;
        }

        let completed = done - failed;
        let mut summary = if ctx.is_cancelled() {
            format!(
                "cancelled after {done}/{total} targets ({completed} enriched, {failed} failed)"
            )
        } else {
            format!("{completed}/{total} targets enriched, {failed} failed")
        };
        if !failed_targets.is_empty() {
            summary.push_str(&format!(" — {}", failed_targets.join("; ")));
        }
        // A batch where every attempted target failed must be a failed job, not a
        // green one whose only signal is a free-text summary. Cancellation keeps
        // its own terminal state, so it is not reclassified here.
        if !ctx.is_cancelled() && done > 0 && completed == 0 {
            return Err(JobError::new(summary));
        }
        Ok(JobOutcome {
            summary: Some(summary),
        })
    }

    async fn pending_targets(
        &self,
        filter: &EnrichmentJobFilter,
    ) -> Result<Vec<EnrichmentJobTarget>, EnrichmentError> {
        let filter = to_db_filter(filter)?;
        let rows = pending_metadata::list(self.pool(), &filter, 0, 0).await?;
        Ok(rows
            .into_iter()
            .map(|row| EnrichmentJobTarget {
                kind: if row.is_show() {
                    EnrichmentTargetKind::Show
                } else {
                    EnrichmentTargetKind::Item
                },
                id: row.id,
                provider: None,
                provider_id: None,
            })
            .collect())
    }

    async fn auto_target(&self, target: &EnrichmentJobTarget) -> Result<(), EnrichmentError> {
        match target.kind {
            EnrichmentTargetKind::Item => {
                let id = ItemId::parse_str(&target.id)
                    .map_err(|e| EnrichmentError::InvalidRequest(e.to_string()))?;
                self.enrich_item_or_full(id).await.map(|_| ())
            }
            EnrichmentTargetKind::Show => {
                let id = ShowId::parse_str(&target.id)
                    .map_err(|e| EnrichmentError::InvalidRequest(e.to_string()))?;
                self.enrich_show_full(id).await.map(|_| ())
            }
        }
    }

    async fn with_target_deadline<T>(
        &self,
        work: impl Future<Output = Result<T, EnrichmentError>>,
    ) -> Result<T, EnrichmentError> {
        let timeout = self.per_item_timeout();
        tokio::time::timeout(timeout, work)
            .await
            .map_err(|_| EnrichmentError::TimedOut(timeout.as_secs()))?
    }

    async fn apply_target(
        &self,
        target: &EnrichmentJobTarget,
        dry_run: bool,
    ) -> Result<(), EnrichmentError> {
        if dry_run {
            let preview = self
                .with_target_deadline(async { Ok(self.preview_target(target).await) })
                .await?;
            return match preview.error {
                Some(error) => Err(EnrichmentError::InvalidRequest(error)),
                None => Ok(()),
            };
        }
        let provider = target
            .provider
            .as_deref()
            .ok_or_else(|| EnrichmentError::InvalidRequest("apply target needs provider".into()))?;
        let provider_id = target.provider_id.as_deref().ok_or_else(|| {
            EnrichmentError::InvalidRequest("apply target needs provider_id".into())
        })?;
        match target.kind {
            EnrichmentTargetKind::Item => {
                let id = ItemId::parse_str(&target.id)
                    .map_err(|e| EnrichmentError::InvalidRequest(e.to_string()))?;
                let committed = self
                    .with_target_deadline(self.admit_item_match(id, provider, provider_id))
                    .await?;
                committed.await
            }
            EnrichmentTargetKind::Show => {
                let id = ShowId::parse_str(&target.id)
                    .map_err(|e| EnrichmentError::InvalidRequest(e.to_string()))?;
                let committed = self
                    .with_target_deadline(self.admit_show_match(id, provider, provider_id))
                    .await?;
                committed.await.map(|_| ())
            }
        }
    }

    async fn preview_target(&self, target: &EnrichmentJobTarget) -> EnrichmentPreviewRow {
        let provider = target.provider.clone().unwrap_or_default();
        let provider_id = target.provider_id.clone().unwrap_or_default();
        let error_row = |error: String| EnrichmentPreviewRow {
            kind: target.kind,
            id: target.id.clone(),
            provider: provider.clone(),
            provider_id: provider_id.clone(),
            title: None,
            year: None,
            media_type: None,
            poster_url: None,
            error: Some(error),
        };

        let (library_type, library_id) = match target.kind {
            EnrichmentTargetKind::Item => match ItemId::parse_str(&target.id) {
                Ok(id) => match media_item::find_with_library_by_id(self.pool(), id).await {
                    Ok(item) => match LibraryType::from_str(&item.library_type) {
                        Ok(lt) => (lt, item.library_id),
                        Err(e) => return error_row(e.to_string()),
                    },
                    Err(e) => return error_row(e.to_string()),
                },
                Err(e) => return error_row(e.to_string()),
            },
            EnrichmentTargetKind::Show => match ShowId::parse_str(&target.id) {
                Ok(id) => match tv_show::find_by_id(self.pool(), id).await {
                    Ok(show) => (LibraryType::Tv, show.library_id),
                    Err(e) => return error_row(e.to_string()),
                },
                Err(e) => return error_row(e.to_string()),
            },
        };

        if provider.trim().is_empty() || provider_id.trim().is_empty() {
            return error_row("apply target needs provider and provider_id".to_owned());
        }

        let language = self.resolved_library_language(&library_id).await;
        let gateway = self.gateway();
        match gateway
            .fetch_provider_details_with_language(&provider, &provider_id, &library_type, &language)
            .await
        {
            Ok(metadata) => EnrichmentPreviewRow {
                kind: target.kind,
                id: target.id.clone(),
                provider,
                provider_id,
                title: Some(metadata.title),
                year: metadata.year,
                media_type: Some(metadata.media_type.to_string()),
                poster_url: metadata.poster_url,
                error: None,
            },
            Err(e) => error_row(e.to_string()),
        }
    }
}

fn validate_config(config: &EnrichmentJobConfig) -> Result<(), EnrichmentError> {
    let has_targets = !config.targets.is_empty();
    if has_targets && config.filter.is_some() {
        return Err(EnrichmentError::InvalidRequest(
            "targets and filter are mutually exclusive".to_owned(),
        ));
    }
    if !has_targets && config.filter.is_none() {
        return Err(EnrichmentError::InvalidRequest(
            "one of targets or filter is required".to_owned(),
        ));
    }
    if config.mode == EnrichmentMode::Apply && config.filter.is_some() {
        return Err(EnrichmentError::InvalidRequest(
            "apply mode requires explicit targets".to_owned(),
        ));
    }
    if config.dry_run && config.mode != EnrichmentMode::Apply {
        return Err(EnrichmentError::InvalidRequest(
            "dry_run is only valid in apply mode".to_owned(),
        ));
    }
    if config.targets.len() > MAX_BULK_TARGETS {
        return Err(EnrichmentError::InvalidRequest(format!(
            "at most {MAX_BULK_TARGETS} explicit targets; use filter for larger sets"
        )));
    }
    if let Some(filter) = &config.filter {
        to_db_filter(filter)?;
    }
    for target in &config.targets {
        match target.kind {
            EnrichmentTargetKind::Item => {
                ItemId::parse_str(&target.id)
                    .map_err(|e| EnrichmentError::InvalidRequest(e.to_string()))?;
            }
            EnrichmentTargetKind::Show => {
                ShowId::parse_str(&target.id)
                    .map_err(|e| EnrichmentError::InvalidRequest(e.to_string()))?;
            }
        }
        match config.mode {
            EnrichmentMode::Auto => {
                if target.provider.is_some() || target.provider_id.is_some() {
                    return Err(EnrichmentError::InvalidRequest(
                        "provider fields are only valid in apply mode".to_owned(),
                    ));
                }
            }
            EnrichmentMode::Apply => {
                if target.provider.as_deref().is_none_or(str::is_empty)
                    || target.provider_id.as_deref().is_none_or(str::is_empty)
                {
                    return Err(EnrichmentError::InvalidRequest(
                        "apply targets need provider and provider_id".to_owned(),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn to_db_filter(filter: &EnrichmentJobFilter) -> Result<PendingMetadataFilter, EnrichmentError> {
    let library_id = match &filter.library_id {
        Some(value) => Some(
            LibraryId::parse_str(value)
                .map_err(|e| EnrichmentError::InvalidRequest(e.to_string()))?,
        ),
        None => None,
    };
    let kind = match &filter.kind {
        Some(value) => Some(PendingKind::parse(value).ok_or_else(|| {
            EnrichmentError::InvalidRequest(format!("unknown pending kind: {value}"))
        })?),
        None => None,
    };
    let bucket = match &filter.bucket {
        Some(value) => Some(PendingBucket::parse(value).ok_or_else(|| {
            EnrichmentError::InvalidRequest(format!("unknown pending bucket: {value}"))
        })?),
        None => None,
    };
    Ok(PendingMetadataFilter {
        library_id,
        kind,
        bucket,
    })
}

/// Active-scoped coalescing key: identical requests (same mode, targets/filter,
/// dry-run) collapse while one is queued or running.
fn dedupe_key(config_json: &serde_json::Value) -> String {
    let payload = config_json.to_string();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in payload.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{JOB_KIND}:{hash:016x}")
}
