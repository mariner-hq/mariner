//! The built-in job catalog.
//!
//! **This is the single registration point.** Adding a job is a factory here
//! plus one line in [`builtin_jobs`]; nothing in `services/mod.rs` or
//! `main.rs` changes. Each factory is a thin adapter over a service; the engine
//! only schedules and dispatches.

use crate::scanner::{ScanOrchestratorError, ScanOrchestratorService};
use crate::services::ops::jobs::{Job, JobContext, JobError, JobExecutor, JobOutcome, QueuePolicy};
use crate::services::{
    ActivityFeedService, AuthService, DbMaintenance, DownloadService, HlsService, ImageMaintenance,
    MaintenanceTask, RemuxService, SubtitleService,
};
use crate::LibraryId;
use std::sync::Arc;

/// Every dependency a built-in job needs. Bundled so `main.rs` passes one
/// value and job wiring stays in this module.
pub struct JobDeps {
    pub scanner: ScanOrchestratorService,
    pub auth: AuthService,
    pub activity_feed: ActivityFeedService,
    pub downloads: DownloadService,
    pub hls: HlsService,
    pub remux: RemuxService,
    pub images: ImageMaintenance,
    pub db: DbMaintenance,
    /// `None` when `[subtitles] pre_extract` is off — the warm job is then not
    /// registered and any existing task is parked by the engine.
    pub subtitles: Option<SubtitleService>,
}

/// Assemble every built-in job. The one place a new job is registered.
pub fn builtin_jobs(deps: JobDeps) -> Vec<Arc<dyn JobExecutor>> {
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
    if let Some(subtitles) = deps.subtitles {
        jobs.push(warm_subtitles_job(subtitles));
    }
    jobs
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

/// `kind = "image_maintenance"`: the artwork cache pass.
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

/// `kind = "activity_prune"`: drop expired activity-feed rows.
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

/// `kind = "session_cleanup"`: delete expired auth sessions. Without this the
/// `sessions` table grows one row per login forever.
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

/// `kind = "db_maintenance"`: refresh SQLite query-planner statistics.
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

/// `kind = "download_transcode"`: prepare one offline copy.
///
/// Concurrency and politeness come from the user-facing policy: one encode at a
/// time, deferring while a live transcode session exists (with a grace period
/// so a binge-watch cannot starve a download indefinitely).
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

/// `kind = "cleanup_downloads"`: expire cached downloads past their TTL.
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

/// `kind = "cleanup_hls"`: drop expired HLS session dirs.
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

/// `kind = "cleanup_remux"`: drop cached fMP4 fragments past their TTL.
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

/// `kind = "warm_subtitles"`: pre-extract embedded text subtitle tracks.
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
