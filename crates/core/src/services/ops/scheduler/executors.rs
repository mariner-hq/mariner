//! Concrete [`JobExecutor`] implementations (MAR-067).
//!
//! Each owning service supplies a thin adapter; the engine
//! ([`super::SchedulerService`]) only schedules and dispatches. Keeping the
//! executors out of the engine module keeps the two responsibilities separate
//! (ADR-075).

use super::{JobContext, JobError, JobExecutor, JobOutcome};
use crate::scanner::ScanOrchestratorService;
use crate::services::{
    ActivityFeedService, DownloadService, HlsService, ImageMaintenance, MaintenanceTask,
    RemuxService, SubtitleService,
};
use crate::LibraryId;
use mariner_db::models::scheduled_task::ScheduleSpec;

// ── Executors ───────────────────────────────────────────────────────────────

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
            Err(crate::scanner::ScanOrchestratorError::Busy)
            | Err(crate::scanner::ScanOrchestratorError::AlreadyScanning) => Ok(JobOutcome {
                summary: Some("skipped — library busy".to_owned()),
            }),
            Err(e) => Err(JobError::new(e.to_string())),
        }
    }
}

/// `kind = "image_maintenance"`: the artwork cache pass.
pub struct ImageMaintenanceExecutor {
    maintenance: ImageMaintenance,
}

impl ImageMaintenanceExecutor {
    pub fn new(maintenance: ImageMaintenance) -> Self {
        Self { maintenance }
    }
}

#[async_trait::async_trait]
impl JobExecutor for ImageMaintenanceExecutor {
    fn kind(&self) -> &'static str {
        "image_maintenance"
    }

    fn label(&self) -> &'static str {
        "Artwork cache maintenance"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Daily { hour: 4, minute: 0 })
    }

    async fn run(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let report = self.maintenance.run(ctx.now).await;
        Ok(JobOutcome {
            summary: Some(format!(
                "freed {} bytes, cleared {} rows",
                report.bytes_freed, report.rows_cleared
            )),
        })
    }
}

/// `kind = "activity_prune"`: drop expired activity-feed rows.
pub struct ActivityPruneExecutor {
    feed: ActivityFeedService,
}

impl ActivityPruneExecutor {
    pub fn new(feed: ActivityFeedService) -> Self {
        Self { feed }
    }
}

#[async_trait::async_trait]
impl JobExecutor for ActivityPruneExecutor {
    fn kind(&self) -> &'static str {
        "activity_prune"
    }

    fn label(&self) -> &'static str {
        "Activity feed prune"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Interval { seconds: 3600 })
    }

    async fn run(&self, ctx: JobContext) -> Result<JobOutcome, JobError> {
        let pruned = self
            .feed
            .prune_expired(ctx.now)
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
        Ok(JobOutcome {
            summary: Some(format!("pruned {pruned} rows")),
        })
    }
}

/// `kind = "cleanup_downloads"`: expire cached downloads past their TTL.
pub struct DownloadCleanupExecutor {
    downloads: DownloadService,
}

impl DownloadCleanupExecutor {
    pub fn new(downloads: DownloadService) -> Self {
        Self { downloads }
    }
}

#[async_trait::async_trait]
impl JobExecutor for DownloadCleanupExecutor {
    fn kind(&self) -> &'static str {
        "cleanup_downloads"
    }

    fn label(&self) -> &'static str {
        "Download cache cleanup"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Interval { seconds: 1800 })
    }

    async fn run(&self, _ctx: JobContext) -> Result<JobOutcome, JobError> {
        let n = self
            .downloads
            .cleanup_expired()
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
        Ok(JobOutcome {
            summary: Some(format!("removed {n}")),
        })
    }
}

/// `kind = "cleanup_hls"`: drop expired HLS session dirs.
pub struct HlsCleanupExecutor {
    hls: HlsService,
}

impl HlsCleanupExecutor {
    pub fn new(hls: HlsService) -> Self {
        Self { hls }
    }
}

#[async_trait::async_trait]
impl JobExecutor for HlsCleanupExecutor {
    fn kind(&self) -> &'static str {
        "cleanup_hls"
    }

    fn label(&self) -> &'static str {
        "HLS session cleanup"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Interval { seconds: 1800 })
    }

    async fn run(&self, _ctx: JobContext) -> Result<JobOutcome, JobError> {
        let n = self
            .hls
            .cleanup_expired()
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
        Ok(JobOutcome {
            summary: Some(format!("removed {n}")),
        })
    }
}

/// `kind = "cleanup_remux"`: drop cached fMP4 fragments past their TTL.
pub struct RemuxCleanupExecutor {
    remux: RemuxService,
}

impl RemuxCleanupExecutor {
    pub fn new(remux: RemuxService) -> Self {
        Self { remux }
    }
}

#[async_trait::async_trait]
impl JobExecutor for RemuxCleanupExecutor {
    fn kind(&self) -> &'static str {
        "cleanup_remux"
    }

    fn label(&self) -> &'static str {
        "Remux cache cleanup"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Interval { seconds: 1800 })
    }

    async fn run(&self, _ctx: JobContext) -> Result<JobOutcome, JobError> {
        let n = self
            .remux
            .cleanup_expired()
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
        Ok(JobOutcome {
            summary: Some(format!("removed {n}")),
        })
    }
}

/// `kind = "warm_subtitles"`: pre-extract embedded text subtitle tracks.
pub struct SubtitleWarmExecutor {
    subtitles: SubtitleService,
}

impl SubtitleWarmExecutor {
    pub fn new(subtitles: SubtitleService) -> Self {
        Self { subtitles }
    }
}

#[async_trait::async_trait]
impl JobExecutor for SubtitleWarmExecutor {
    fn kind(&self) -> &'static str {
        "warm_subtitles"
    }

    fn label(&self) -> &'static str {
        "Subtitle pre-extraction"
    }

    fn default_spec(&self) -> Option<ScheduleSpec> {
        Some(ScheduleSpec::Interval { seconds: 1800 })
    }

    async fn run(&self, _ctx: JobContext) -> Result<JobOutcome, JobError> {
        let warmed = self
            .subtitles
            .warm_pending(200)
            .await
            .map_err(|e| JobError::new(e.to_string()))?;
        Ok(JobOutcome {
            summary: Some(format!("warmed {warmed} items")),
        })
    }
}
