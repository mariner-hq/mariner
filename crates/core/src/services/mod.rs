//! Application services — the use-case layer between HTTP handlers and
//! repositories.
//!
//! Dependency direction: `api` → `services` → `models` (repositories).
//! Handlers coordinate requests and map results to DTOs; services implement
//! use cases, coordinate repositories, and own business rules. Each service
//! represents exactly one business capability.

pub mod catalog;
pub mod error;
pub mod identity;
pub mod media;
pub mod ops;
pub mod social;
pub mod theme;

// Flat module aliases: services are grouped into bounded-context directories,
// but the historical `services::<name>::…` paths stay valid so call sites and
// the type façade below are unaffected by the regrouping.
pub use catalog::{
    browse, collection, enrichment, favorite, genre, home, image, item, library, mount_health,
    music, overrides, person, search, show, smart_playlist, technical_info,
};
pub use identity::{access, auth, device, oidc, parental, profile, user, viewer};
pub use media::{
    download, hls, markers, playback, probe, remux, stream, subtitle, transcode, trickplay,
};
pub use ops::{
    activity_feed, backup, cache_cleaner, db_maintenance, duplicates, jobs, maintenance,
    reconciliation, schedule, scheduler, session_diagnostics, settings, system, webhook,
};
pub use social::{party, share};
pub use theme::{
    contract, default_theme_id, ResolvedTheme, ThemeCapabilities, ThemeError, ThemeLayout,
    ThemeManifest, ThemeRegistry, ThemeService, ThemeSource, ThemeSummary,
};

pub use access::{
    assert_item_grant, assert_season_grant, assert_show_grant, can_access_library,
    granted_library_ids,
};
pub use activity_feed::{ActivityFeedError, ActivityFeedService};
pub use auth::{AuthService, ValidatedSession, SESSION_TOUCH_INTERVAL_SECONDS};
pub use backup::{apply_pending_restore, BackupError, BackupService, RestoreAccepted};
pub use browse::{
    BrowseService, EnrichedItem, EpisodeArtSource, LibraryItem, PaginatedItemsResult,
    PaginatedLibraryResult, TechnicalInfoDetail, TvSeasonEntry, TvShowEntry,
};
pub use cache_cleaner::CacheCleaner;
pub use collection::{CollectionService, CollectionWithCount};
pub use db_maintenance::DbMaintenance;
pub use device::{parse_user_agent, DeviceLabel, DeviceService};
pub use download::{
    status_from_parts, status_of, DownloadActor, DownloadCodec, DownloadEncoders, DownloadLimits,
    DownloadOptions, DownloadRendition, DownloadRequest, DownloadService, DownloadServiceError,
    DownloadStatus, DownloadWithJob, OriginalInfo, ServedDownload, ServedOriginal,
};
pub use duplicates::{DuplicateService, ResolveDuplicates};
pub use enrichment::{
    EnrichmentError, EnrichmentFailure, EnrichmentQueue, EnrichmentReport, EnrichmentService,
    EnrichmentTask, EnrichmentWorkerPool,
};
pub use error::ServiceError;
pub use favorite::FavoriteService;
pub use genre::{GenreService, GenreWithCount};
#[cfg(any(test, feature = "test-utils"))]
pub use hls::HlsTestSessionSeed;
pub use hls::{
    HlsService, HlsServiceError, HlsSessionInfo, HlsSessionOptions, HlsSessionOwner,
    HlsSessionScope, HlsSessionSnapshot, HlsSourceIdentity, PlaybackRequest, StartedHlsSession,
};
pub use home::{HomeFeed, HomeRow, HomeService};
pub use image::{CachedImage, ImageResolution, ImageService, ImageServiceError};
pub use item::ItemService;
pub use jobs::{
    CancelToken, EnqueueOutcome, EnqueueRequest, ExecutorRegistry, Job, JobContext, JobError,
    JobExecutor, JobKindInfo, JobOrigin, JobOutcome, JobProgressUpdate, ProgressReporter,
    ProgressSink, QueueConfig, QueueError, QueuePolicy, QueueRecoveryReport, QueueService,
    QueueSummary, RecoverPolicy, WATCHED_PRIORITY,
};
pub use library::guess_library_type;
pub use library::{DetectedFolder, LibraryService, LibraryWithCount, UpdateLibraryParams};
pub use maintenance::{run_all, ImageMaintenance, MaintenanceReport, MaintenanceTask};
pub use markers::{
    AnalysisSettings, ManualUpdate, MarkerAnalysisService, MarkerAnalysisState, MarkerPoolStatus,
    MarkerService, MarkerServiceError, MarkerTimes, StructuralConfig,
    JOB_KIND as MARKER_ANALYSIS_JOB_KIND,
};
pub use mount_health::{
    FilesystemProbe, MountError, MountHealth, MountHealthConfig, MountProbe, MountProbeError,
    MountSnapshot, MountState, MountStatus,
};
pub use music::MusicService;
pub use oidc::{OidcCallbackResult, OidcService};
pub use overrides::{OverrideDetail, OverrideService};
pub use party::{
    PartyActor, PartyChatKind, PartyChatMessage, PartyControl, PartyError, PartyRegistry,
    PartyService, PartySessionOps, PartyState, PartySummary, PartyTransportView, PartyView,
};
pub use person::{PersonService, PersonWithCount};
pub use playback::{PlaybackService, PlaybackSessionOptions, PositionUpdate};
pub use probe::{
    ProbeBatchReport, ProbeFailure, ProbeInput, ProbeOutcome, ProbeService,
    JOB_KIND as PROBE_JOB_KIND,
};
pub use profile::{PreferenceApplied, PreferenceValue, ProfileService};
pub use reconciliation::{
    reconcile_database, DatabaseReport, HlsSweepReport, OrphanProcessReport, RemuxSweepReport,
    StartupReconciler, StartupReport, TempSweepReport, DEFAULT_STALE_PARTIAL_GRACE,
    MAX_REPORTED_ERRORS, MAX_SWEEP_ENTRIES,
};
pub use remux::{
    GrowingRemux, RemuxError, RemuxJobSnapshot, RemuxRunError, RemuxRunner, RemuxService,
    RemuxTarget,
};
pub use schedule::{ScanSchedule, ScheduleError, ScheduleService, SCAN_KIND};
pub use scheduler::{
    builtin_jobs, marker_analysis_job, probe_job, trickplay_job, JobDeps, ScanLibraryExecutor,
    SchedulerService,
};
pub use search::{SearchResult, SearchService};
pub use session_diagnostics::{
    ActiveSessions, SessionCoverage, SessionDiagnostic, SessionDiagnosticsService, SessionKind,
    SessionPermits, SessionScope, SessionServePlan, SessionServeReason, SessionSource,
    MAX_LISTED_SESSIONS,
};
pub use settings::{
    EditableSettingInfo, ReadOnlySettingInfo, SettingApplied, SettingsError, SettingsService,
    SettingsSnapshot,
};
pub use share::ShareService;
pub use show::{SeasonDetail, ShowDetail, ShowService};
pub use smart_playlist::SmartPlaylistService;
pub use stream::{
    ByteRange, MediaServePlan, ParseRangeResult, ServingRequest, StreamError, StreamMetadata,
    StreamService,
};
pub use subtitle::{ServedSubtitle, SubtitleService, SubtitleServiceError};
pub use system::{
    CacheDir, LibraryStorage, NeedsReviewKind, NeedsReviewPage, OidcStatus, StorageDirs,
    SystemCounts, SystemService,
};
pub use technical_info::TechnicalInfoService;
pub use transcode::{TranscodeProfile, TranscodeService};
pub use trickplay::{
    TrickplayGenerateReport, TrickplayPoolStatus, TrickplayService, TrickplayServiceError,
    JOB_KIND as TRICKPLAY_JOB_KIND,
};
pub use user::{CreateUserParams, PinCheck, UpdateUserParams, UserService};
pub use viewer::Viewer;
pub use webhook::{WebhookError, WebhookService};
