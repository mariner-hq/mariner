//! The built-in job catalog and its single registration point: a factory here
//! plus one line in [`builtin_jobs`]. Factories are thin adapters over services;
//! the engine only schedules and dispatches.

use crate::LibraryId;
use crate::scanner::{ScanOrchestratorError, ScanOrchestratorService};
use crate::services::backup::RestoreCleanup;
use crate::services::ops::jobs::{Job, JobContext, JobError, JobExecutor, JobOutcome, QueuePolicy};
use crate::services::{
    ActivityFeedService, AuthService, DbMaintenance, DownloadService, EnrichmentService,
    HlsService, ImageMaintenance, MaintenanceTask, MarkerAnalysisService, ProbeService,
    RemuxService, SubtitleService, TrickplayService,
};
use std::sync::Arc;

/// Every dependency a built-in job needs, bundled so `main.rs` passes one value.
pub struct JobDeps {
    pub scanner: ScanOrchestratorService,
    pub auth: AuthService,
    pub activity_feed: ActivityFeedService,
    pub downloads: DownloadService,
    pub hls: HlsService,
    pub remux: RemuxService,
    pub images: ImageMaintenance,
    pub db: DbMaintenance,
    /// `None` when `[subtitles] pre_extract` is off; existing tasks are parked.
    pub subtitles: Option<SubtitleService>,
    /// `None` when `[trickplay] enabled` is off; queued jobs fail as unknown kind.
    pub trickplay: Option<TrickplayService>,
    /// `None` when `[markers] enabled` / auto-detection is off.
    pub markers: Option<MarkerAnalysisService>,
    /// `None` when `[enrichment] probe_enabled` is off.
    pub probe: Option<ProbeService>,
    /// On-demand metadata enrichment (`enrich` kind).
    pub enrichment: Option<EnrichmentService>,
}

/// Catalog for callers without a local database path.
pub fn builtin_jobs(deps: JobDeps, queue_max_concurrent: usize) -> Vec<Arc<dyn JobExecutor>> {
    catalog(deps, queue_max_concurrent, None)
}

impl JobDeps {
    pub fn with_restore_cleanup(
        self,
        queue_max_concurrent: usize,
        cleanup: RestoreCleanup,
    ) -> Vec<Arc<dyn JobExecutor>> {
        catalog(self, queue_max_concurrent, Some(cleanup))
    }
}

fn catalog(
    deps: JobDeps,
    queue_max_concurrent: usize,
    cleanup: Option<RestoreCleanup>,
) -> Vec<Arc<dyn JobExecutor>> {
    let mut jobs = vec![
        scan_job(deps.scanner),
        image_maintenance_job(deps.images),
        activity_prune_job(deps.activity_feed),
        session_cleanup_job(deps.auth),
        db_maintenance_job(deps.db),
        downloads_cleanup_job(deps.downloads.clone()),
        download_transcode_job(deps.downloads),
        hls_cleanup_job(deps.hls),
        remux_cleanup_job(deps.remux),
    ];
    if let Some(cleanup) = cleanup {
        jobs.push(restore_cleanup_job(cleanup));
    }
    if let Some(subtitles) = deps.subtitles {
        jobs.push(warm_subtitles_job(subtitles));
    }
    if let Some(trickplay) = deps.trickplay {
        jobs.push(trickplay_job(trickplay));
    }
    if let Some(markers) = deps.markers {
        jobs.push(marker_analysis_job(markers));
    }
    if let Some(probe) = deps.probe {
        jobs.push(probe_job_with_global_limit(
            probe.clone(),
            queue_max_concurrent,
        ));
        jobs.push(probe_scan_job_with_global_limit(
            probe,
            queue_max_concurrent,
        ));
    }
    if let Some(enrichment) = deps.enrichment {
        jobs.push(enrich_job(enrichment.clone()));
        jobs.push(metadata_refresh_job(enrichment));
    }
    jobs
}

/// `kind = "enrich"`: metadata re-matching or an explicit apply for one target
/// list/filter. One job per request; the handler reports progress and checks the
/// cancel token between targets.
pub(super) fn enrich_job(enrichment: EnrichmentService) -> Arc<dyn JobExecutor> {
    Job::new(crate::services::enrichment::JOB_KIND, "Metadata enrichment")
        .queue(QueuePolicy::new().with_concurrency(1).with_max_attempts(1))
        .on(move |ctx| {
            let enrichment = enrichment.clone();
            async move { enrichment.run_bulk_job(ctx).await }
        })
        .executor()
}

/// `kind = "metadata_refresh"`: refresh due matched movies/shows from their
/// stored provider ids. Per-row failures are persisted for retry by the
/// refresh state table, so the job itself only fails on systemic errors.
pub(super) fn metadata_refresh_job(enrichment: EnrichmentService) -> Arc<dyn JobExecutor> {
    Job::new(crate::services::REFRESH_JOB_KIND, "Metadata refresh")
        .daily(3, 0)
        .on(move |ctx| {
            let enrichment = enrichment.clone();
            async move { enrichment.run_refresh_job(ctx).await }
        })
        .executor()
}

/// `kind = "scan"`: start the library's scan. A busy library is success (the
/// next window fires normally) so it is never retried every tick.
pub struct ScanLibraryExecutor {
    scanner: ScanOrchestratorService,
}

impl ScanLibraryExecutor {
    pub fn new(scanner: ScanOrchestratorService) -> Self {
        Self { scanner }
    }
}

#[async_trait::async_trait]
impl JobExecutor for ScanLibraryExecutor {
    fn kind(&self) -> &'static str {
        "scan"
    }

    fn label(&self) -> &'static str {
        "Library scan"
    }

    fn requires_subject(&self) -> bool {
        true
    }

    async fn run(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let subject = ctx
            .subject
            .ok_or_else(|| JobError::new("scan task requires a library subject"))?;
        let library_id =
            LibraryId::parse_str(&subject).map_err(|e| JobError::new(e.to_string()))?;
        match self.scanner.start(library_id).await {
            Ok(()) => Ok(JobOutcome::default()),
            Err(ScanOrchestratorError::Busy) | Err(ScanOrchestratorError::AlreadyScanning) => {
                Ok(JobOutcome {
                    summary: Some("skipped — library busy".to_owned()),
                })
            }
            Err(e) => Err(JobError::new(e.to_string())),
        }
    }
}

pub(super) fn scan_job(scanner: ScanOrchestratorService) -> Arc<dyn JobExecutor> {
    Arc::new(ScanLibraryExecutor::new(scanner))
}

pub(super) fn image_maintenance_job(images: ImageMaintenance) -> Arc<dyn JobExecutor> {
    Job::new("image_maintenance", "Artwork cache maintenance")
        .daily(4, 0)
        .on(move |ctx| {
            let images = images.clone();
            async move {
                let report = images.run(ctx.now).await;
                Ok(JobOutcome {
                    summary: Some(format!(
                        "freed {} bytes, cleared {} rows",
                        report.bytes_freed, report.rows_cleared
                    )),
                })
            }
        })
        .executor()
}

pub(super) fn activity_prune_job(feed: ActivityFeedService) -> Arc<dyn JobExecutor> {
    Job::new("activity_prune", "Activity feed prune")
        .interval(3600)
        .on(move |ctx| {
            let feed = feed.clone();
            async move {
                let pruned = feed
                    .prune_expired(ctx.now)
                    .await
                    .map_err(|e| JobError::new(e.to_string()))?;
                Ok(JobOutcome {
                    summary: Some(format!("pruned {pruned} rows")),
                })
            }
        })
        .executor()
}

/// Without this the `sessions` table grows one row per login forever.
pub(super) fn session_cleanup_job(auth: AuthService) -> Arc<dyn JobExecutor> {
    Job::new("session_cleanup", "Expired session cleanup")
        .interval(3600)
        .on(move |_ctx| {
            let auth = auth.clone();
            async move {
                let removed = auth
                    .cleanup_expired()
                    .await
                    .map_err(|e| JobError::new(e.to_string()))?;
                Ok(JobOutcome {
                    summary: Some(format!("removed {removed} expired sessions")),
                })
            }
        })
        .executor()
}

pub(super) fn db_maintenance_job(db: DbMaintenance) -> Arc<dyn JobExecutor> {
    Job::new("db_maintenance", "Database maintenance")
        .daily(3, 30)
        .on(move |_ctx| {
            let db = db.clone();
            async move {
                db.run().await.map_err(|e| JobError::new(e.to_string()))?;
                Ok(JobOutcome {
                    summary: Some("optimized query-planner stats".to_owned()),
                })
            }
        })
        .executor()
}

/// One encode at a time, deferring while a live transcode session exists (with
/// a grace period so a binge-watch cannot starve a download indefinitely).
pub(super) fn download_transcode_job(downloads: DownloadService) -> Arc<dyn JobExecutor> {
    let limits = downloads.limits();
    Job::new(
        crate::services::media::download::JOB_KIND,
        "Download preparation",
    )
    .queue(
        QueuePolicy::new()
            .with_concurrency(limits.max_concurrent)
            // A wedged ffmpeg (dead mount, hung GPU) would otherwise hold the
            // only permit forever; 12 h is beyond any realistic encode.
            .with_timeout_seconds(12 * 3600)
            .with_politeness(600),
    )
    .on(move |ctx| {
        let downloads = downloads.clone();
        async move { downloads.run_job(ctx).await }
    })
    .executor()
}

pub(super) fn restore_cleanup_job(cleanup: RestoreCleanup) -> Arc<dyn JobExecutor> {
    Job::new("cleanup_restore", "Restore temporary file cleanup")
        .interval(1800)
        .on(move |_ctx| {
            // Each run owns its capability independently of the catalog.
            let cleanup = cleanup.clone();
            async move {
                let count = cleanup
                    .run()
                    .await
                    .map_err(|e| JobError::new(e.to_string()))?;
                Ok(JobOutcome {
                    summary: Some(format!("cleaned {count} restore attempts")),
                })
            }
        })
        .executor()
}

pub(super) fn downloads_cleanup_job(downloads: DownloadService) -> Arc<dyn JobExecutor> {
    Job::new("cleanup_downloads", "Download cache cleanup")
        .interval(1800)
        .on(move |_ctx| {
            let downloads = downloads.clone();
            async move {
                let n = downloads
                    .cleanup_expired()
                    .await
                    .map_err(|e| JobError::new(e.to_string()))?;
                Ok(JobOutcome {
                    summary: Some(format!("removed {n}")),
                })
            }
        })
        .executor()
}

pub(super) fn hls_cleanup_job(hls: HlsService) -> Arc<dyn JobExecutor> {
    Job::new("cleanup_hls", "HLS session cleanup")
        .interval(1800)
        .on(move |_ctx| {
            let hls = hls.clone();
            async move {
                let n = hls
                    .cleanup_expired()
                    .await
                    .map_err(|e| JobError::new(e.to_string()))?;
                Ok(JobOutcome {
                    summary: Some(format!("removed {n}")),
                })
            }
        })
        .executor()
}

pub(super) fn remux_cleanup_job(remux: RemuxService) -> Arc<dyn JobExecutor> {
    Job::new("cleanup_remux", "Remux cache cleanup")
        .interval(1800)
        .on(move |_ctx| {
            let remux = remux.clone();
            async move {
                let n = remux
                    .cleanup_expired()
                    .await
                    .map_err(|e| JobError::new(e.to_string()))?;
                Ok(JobOutcome {
                    summary: Some(format!("removed {n}")),
                })
            }
        })
        .executor()
}

/// Probe jobs are latency-critical: enrichment and item detail wait on them, so
/// they outrank background maintenance and sprite work.
const PROBE_PRIORITY: i64 = 100;

/// Whole-file background media work can be long; this cap only exists so a
/// wedged process can never hold a permit forever.
const BACKGROUND_MEDIA_TIMEOUT_SECONDS: u64 = 12 * 60 * 60;

/// One ffprobe is bounded internally by `[enrichment] probe_timeout_seconds`;
/// this job cap is the outer safety net.
const PROBE_JOB_TIMEOUT_SECONDS: u64 = 10 * 60;

/// Concurrency is the configured worker width. The kind is polite with no grace
/// — it parks while playback is live, except the watched item, which is enqueued
/// at [`crate::services::WATCHED_PRIORITY`] and exempted by the queue's gate.
/// Failures are recorded in `job_runs` and retried by the next sweep, so corrupt
/// files spend no attempt budget.
pub fn trickplay_job(trickplay: TrickplayService) -> Arc<dyn JobExecutor> {
    let concurrency = trickplay.max_concurrent();
    Job::new(
        crate::services::TRICKPLAY_JOB_KIND,
        "Trickplay sprite generation",
    )
    .subject()
    .queue(
        QueuePolicy::new()
            .with_concurrency(concurrency)
            .with_timeout_seconds(BACKGROUND_MEDIA_TIMEOUT_SECONDS)
            .with_politeness(0),
    )
    .on(move |ctx| {
        let trickplay = trickplay.clone();
        async move { trickplay.run_job(ctx).await }
    })
    .executor()
}

/// The `marker_analysis` DB row is the retry gate: failures record a
/// backoff/ceiling and the freshness predicate decides re-enqueue. Polite like
/// trickplay, with the watched season exempted at enqueue time.
pub fn marker_analysis_job(markers: MarkerAnalysisService) -> Arc<dyn JobExecutor> {
    let concurrency = markers.max_concurrent();
    Job::new(
        crate::services::MARKER_ANALYSIS_JOB_KIND,
        "Intro/credits analysis",
    )
    .subject()
    .queue(
        QueuePolicy::new()
            .with_concurrency(concurrency)
            .with_timeout_seconds(BACKGROUND_MEDIA_TIMEOUT_SECONDS)
            .with_politeness(0),
    )
    .on(move |ctx| {
        let markers = markers.clone();
        async move { markers.run_job(ctx).await }
    })
    .executor()
}

/// Highest priority of the background kinds (the scan pipeline's metadata work
/// depends on it) and never polite — a probe is a short bounded read, not a GPU
/// job. A failed probe records the verdict; the next scan or item-detail request
/// re-enqueues the item.
pub fn probe_job(probe: ProbeService) -> Arc<dyn JobExecutor> {
    probe_job_with_global_limit(probe, usize::MAX)
}

/// Probe width that always leaves one global queue slot free for interactive
/// work (notably `download_transcode`); otherwise probe's per-kind width can
/// equal the global cap and an admitted download waits behind the whole backlog.
/// Shared by the probe service construction and both probe job policies.
pub fn probe_concurrency(probe_max_concurrent: usize, queue_max_concurrent: usize) -> usize {
    probe_max_concurrent.min(queue_max_concurrent.saturating_sub(1).max(1))
}

/// Production constructor: reserves one global queue slot for interactive work
/// so a scan's probe backlog cannot fill every slot.
pub fn probe_job_with_global_limit(
    probe: ProbeService,
    queue_max_concurrent: usize,
) -> Arc<dyn JobExecutor> {
    let concurrency = probe_concurrency(probe.max_concurrent(), queue_max_concurrent);
    Job::new(crate::services::PROBE_JOB_KIND, "Technical probe")
        .subject()
        .queue(
            QueuePolicy::new()
                .with_concurrency(concurrency)
                .with_priority(PROBE_PRIORITY)
                .with_timeout_seconds(PROBE_JOB_TIMEOUT_SECONDS),
        )
        .on(move |ctx| {
            let probe = probe.clone();
            async move { probe.run_job(ctx).await }
        })
        .executor()
}

/// Bulk scan probe pass: one job per scan run pages the durable pending set.
/// The shared probe semaphore bounds ffprobe processes across concurrent scans,
/// so the kind's concurrency only bounds how many scan runs hold queue slots.
pub fn probe_scan_job(probe: ProbeService) -> Arc<dyn JobExecutor> {
    probe_scan_job_with_global_limit(probe, usize::MAX)
}

pub fn probe_scan_job_with_global_limit(
    probe: ProbeService,
    queue_max_concurrent: usize,
) -> Arc<dyn JobExecutor> {
    let concurrency = probe_concurrency(probe.max_concurrent(), queue_max_concurrent);
    Job::new(
        crate::services::probe::SCAN_JOB_KIND,
        "Technical probe scan",
    )
    .subject()
    .queue(
        QueuePolicy::new()
            .with_concurrency(concurrency)
            .with_priority(PROBE_PRIORITY),
    )
    .on(move |ctx| {
        let probe = probe.clone();
        async move { probe.run_scan_job(ctx).await }
    })
    .executor()
}

pub(super) fn warm_subtitles_job(subtitles: SubtitleService) -> Arc<dyn JobExecutor> {
    Job::new("warm_subtitles", "Subtitle pre-extraction")
        .interval(1800)
        .on(move |_ctx| {
            let subtitles = subtitles.clone();
            async move {
                let warmed = subtitles
                    .warm_pending(200)
                    .await
                    .map_err(|e| JobError::new(e.to_string()))?;
                Ok(JobOutcome {
                    summary: Some(format!("warmed {warmed} items")),
                })
            }
        })
        .executor()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{AnalysisSettings, RecoverPolicy, StructuralConfig};
    use crate::test_support::test_db;
    use std::path::Path;

    struct StubRunner;

    #[async_trait::async_trait]
    impl mariner_media::trickplay::TrickplayRunner for StubRunner {
        async fn generate_sprite(
            &self,
            _input: &Path,
            _output: &Path,
            _tile_rows: u32,
        ) -> Result<bool, mariner_media::trickplay::TrickplayError> {
            Ok(false)
        }

        fn uses_hwaccel(&self) -> bool {
            false
        }
    }

    fn analysis_settings() -> AnalysisSettings {
        AnalysisSettings {
            intro_window_seconds: 300,
            credits_window_seconds: 300,
            intro_window_fraction: 0.5,
            credits_window_fraction: 0.5,
            min_episodes_for_detection: 3,
            consensus_ratio: 0.5,
            fingerprint_tolerance: 8,
            min_season_coverage: 0.5,
            max_analysis_attempts: 3,
            analysis_backoff_base_seconds: 3600,
        }
    }

    /// Probe outranks media work, both background kinds are polite, and every
    /// kind recovers by requeueing after an interruption.
    #[tokio::test]
    async fn migrated_kinds_are_registered_with_their_policies() {
        let db = test_db().await;
        let cache = tempfile::TempDir::new().expect("tempdir");
        let trickplay = TrickplayService::new(
            db.pool.clone(),
            Arc::new(StubRunner),
            cache.path().to_path_buf(),
            10,
            320,
            180,
            10,
            3,
            crate::events::EventBus::new(),
        );
        let markers = MarkerAnalysisService::new(
            db.pool.clone(),
            db.handle.clone(),
            1,
            analysis_settings(),
            StructuralConfig::default(),
        )
        .with_max_concurrent(2);
        let probe = ProbeService::new_for_test(db.pool.clone(), 8, db.handle.clone()).await;

        let trickplay = trickplay_job(trickplay);
        let markers = marker_analysis_job(markers);
        let probe_scan = probe_scan_job_with_global_limit(probe.clone(), 8);
        let probe = probe_job_with_global_limit(probe, 8);

        assert_eq!(trickplay.kind(), crate::services::TRICKPLAY_JOB_KIND);
        assert_eq!(markers.kind(), crate::services::MARKER_ANALYSIS_JOB_KIND);
        assert_eq!(probe.kind(), crate::services::PROBE_JOB_KIND);
        assert_eq!(probe_scan.kind(), crate::services::PROBE_SCAN_JOB_KIND);

        let trickplay_policy = trickplay.queue_policy().expect("queueable");
        assert_eq!(trickplay_policy.concurrency, 3);
        assert!(trickplay_policy.politeness);
        assert_eq!(trickplay_policy.politeness_grace_seconds, 0);
        assert_eq!(trickplay_policy.recover, RecoverPolicy::Requeue);
        assert_eq!(trickplay_policy.timeout_seconds, Some(12 * 60 * 60));

        let marker_policy = markers.queue_policy().expect("queueable");
        assert_eq!(marker_policy.concurrency, 2);
        assert!(marker_policy.politeness);

        let probe_policy = probe.queue_policy().expect("queueable");
        // One global slot is reserved for interactive work: probe max 8 with
        // global 8 leaves 7 probe slots so an admitted download can start.
        assert_eq!(probe_policy.concurrency, 7);
        assert_eq!(probe_policy.priority, PROBE_PRIORITY);
        assert!(!probe_policy.politeness);
        assert!(probe_policy.priority > trickplay_policy.priority);

        let scan_policy = probe_scan.queue_policy().expect("queueable");
        assert_eq!(scan_policy.concurrency, 7);
        assert_eq!(scan_policy.priority, PROBE_PRIORITY);
        assert_eq!(scan_policy.timeout_seconds, None);
        assert_eq!(scan_policy.recover, RecoverPolicy::Requeue);
        assert!(!scan_policy.politeness);

        // The reserve follows the global cap, including tiny configurations;
        // a narrow probe setting is never widened.
        assert_eq!(probe_concurrency(8, 8), 7);
        assert_eq!(probe_concurrency(8, 4), 3);
        assert_eq!(probe_concurrency(8, 1), 1);
        assert_eq!(probe_concurrency(2, 8), 2);
    }

    #[tokio::test]
    async fn metadata_refresh_job_is_seeded_daily() {
        let db = test_db().await;
        let enrichment = EnrichmentService::new_for_test(
            db.pool.clone(),
            mariner_providers::gateway::Gateway::new(),
            crate::events::EventBus::new(),
            db.handle.clone(),
        )
        .await;
        let job = metadata_refresh_job(enrichment);
        assert_eq!(job.kind(), crate::services::REFRESH_JOB_KIND);
        assert_eq!(
            job.default_spec(),
            Some(mariner_db::models::scheduled_task::ScheduleSpec::Daily { hour: 3, minute: 0 })
        );
    }
}
