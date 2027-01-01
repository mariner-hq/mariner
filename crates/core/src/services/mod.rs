//! Application services — the use-case layer between HTTP handlers and repositories:
//! `api` → `services` → `models`, each service owning exactly one business capability.

pub mod catalog;
pub mod error;
pub mod identity;
pub mod media;
pub mod ops;
pub mod social;
pub mod theme;

// Flat module aliases: services are grouped into bounded-context directories, but the
// historical `services::<name>::…` paths stay valid for call sites and the type façade.
pub use catalog::{
    browse, collection, enrichment, favorite, genre, home, image, item, library, mount_health,
    music, overrides, person, search, show, smart_playlist, technical_info,
};
pub use identity::{access, auth, device, oidc, parental, profile, user, viewer};
pub use media::{
    download, hls, markers, playback, playback_grants, probe, probe_state, remux, stream, subtitle,
    transcode, trickplay,
};
pub use ops::{
    activity_feed, backup, cache_cleaner, db_maintenance, duplicates, jobs, maintenance,
    provider_validation, reconciliation, schedule, scheduler, session_diagnostics, settings,
    system, webhook,
};
pub use social::{party, share};
pub use theme::{
    ResolvedTheme, ThemeCapabilities, ThemeError, ThemeLayout, ThemeManifest, ThemeRegistry,
    ThemeService, ThemeSource, ThemeSummary, contract, default_theme_id,
};

pub use access::{
    assert_item_grant, assert_season_grant, assert_show_grant, can_access_library,
    granted_library_ids,
};
pub use activity_feed::{ActivityFeedError, ActivityFeedService};
pub use auth::{AuthService, SESSION_TOUCH_INTERVAL_SECONDS, ValidatedSession};
pub use backup::{BackupError, BackupService, RestoreAccepted, apply_pending_restore};
pub use browse::{
    BrowseService, EnrichedItem, EpisodeArtSource, ItemSummary, LibraryItem, PaginatedItemsResult,
    PaginatedLibraryResult, TechnicalInfoDetail, TvShowSummary,
};
pub use cache_cleaner::CacheCleaner;
pub use collection::{CollectionService, CollectionWithCount};
pub use db_maintenance::DbMaintenance;
pub use device::{DeviceLabel, DeviceService, parse_user_agent};
pub use download::{
    DownloadActor, DownloadCodec, DownloadEncoders, DownloadLimits, DownloadOptions,
    DownloadRendition, DownloadRequest, DownloadService, DownloadServiceError, DownloadStatus,
    DownloadWithJob, OriginalInfo, ServedDownload, ServedOriginal, status_from_parts, status_of,
};
pub use duplicates::{DuplicateService, ResolveDuplicates};
pub use enrichment::{
    EnrichmentError, EnrichmentFailure, EnrichmentJobConfig, EnrichmentJobFilter,
    EnrichmentJobTarget, EnrichmentMode, EnrichmentPreviewRow, EnrichmentQueue, EnrichmentReport,
    EnrichmentService, EnrichmentTargetKind, EnrichmentTask, EnrichmentWorkerPool, GatewayHandle,
    JOB_KIND, MAX_BULK_TARGETS, MAX_PREVIEW_TARGETS, MetadataRefreshProviderStatus,
    MetadataRefreshStatus, PendingEnrichmentPage, REFRESH_JOB_KIND,
};
pub use error::ServiceError;
pub use favorite::FavoriteService;
pub use genre::{GenreService, GenreWithCount};
#[cfg(any(test, feature = "test-utils"))]
pub use hls::HlsTestSessionSeed;
pub use hls::{
    HlsService, HlsServiceError, HlsSessionInfo, HlsSessionOptions, HlsSessionOwner,
    HlsSessionScope, HlsSessionSnapshot, HlsSourceIdentity, HlsSupervisorLimits, PlaybackRequest,
    SegmentReaderPermit, StartedHlsSession, guest_reader_key,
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
pub use maintenance::{ImageMaintenance, MaintenanceReport, MaintenanceTask, run_all};
pub use mariner_db::models::{
    PendingBucket, PendingKind, PendingMetadataFilter, PendingMetadataRow,
};
pub use markers::{
    AnalysisSettings, JOB_KIND as MARKER_ANALYSIS_JOB_KIND, ManualUpdate, MarkerAnalysisService,
    MarkerAnalysisState, MarkerPoolStatus, MarkerService, MarkerServiceError, MarkerTimes,
    StructuralConfig,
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
    JOB_KIND as PROBE_JOB_KIND, ProbeBatchReport, ProbeFailure, ProbeInput, ProbeOutcome,
    ProbeService, SCAN_JOB_KIND as PROBE_SCAN_JOB_KIND,
};
pub use probe_state::{
    PROBE_BACKOFF_BASE_SECONDS, PROBE_BACKOFF_CAP_SECONDS, PROBE_MAX_ATTEMPTS, ProbeStatus,
    ProbeStatusView, background_retry_due, effective_probe_status, on_demand_probe_allowed,
};
pub use profile::{PreferenceApplied, PreferenceValue, ProfileService};
pub use provider_validation::{
    CredentialCheck, CredentialDisposition, LiveProviderCredentialValidator, ProviderCredential,
    ProviderCredentialState, ProviderCredentialStatus, ProviderCredentialValidator,
    ProviderGatewayStatus,
};
pub use reconciliation::{
    DEFAULT_STALE_PARTIAL_GRACE, DatabaseReport, HlsSweepReport, MAX_REPORTED_ERRORS,
    MAX_SWEEP_ENTRIES, OrphanProcessReport, RemuxSweepReport, StartupReconciler, StartupReport,
    TempSweepReport, reconcile_database,
};
pub use remux::{
    GrowingRemux, RemuxError, RemuxJobSnapshot, RemuxRunError, RemuxRunner, RemuxService,
    RemuxTarget,
};
pub use schedule::{SCAN_KIND, ScanSchedule, ScheduleError, ScheduleService};
pub use scheduler::{
    JobDeps, ScanLibraryExecutor, SchedulerService, builtin_jobs, marker_analysis_job,
    probe_concurrency, probe_job, probe_scan_job, trickplay_job,
};
pub use search::{SearchResult, SearchService};
pub use session_diagnostics::{
    ActiveSessions, MAX_LISTED_SESSIONS, SessionCoverage, SessionDiagnostic,
    SessionDiagnosticsService, SessionKind, SessionPermits, SessionScope, SessionServePlan,
    SessionServeReason, SessionSource,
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
pub use subtitle::{ServedSubtitle, SubtitleBurnIn, SubtitleService, SubtitleServiceError};
pub use system::{
    CacheDir, LibraryStorage, NeedsReviewKind, NeedsReviewPage, OidcStatus, ShowEpisodeGaps,
    StorageDirs, SystemCounts, SystemService,
};
pub use technical_info::TechnicalInfoService;
pub use transcode::{TranscodeByteStream, TranscodeLease, TranscodeProfile, TranscodeService};
pub use trickplay::{
    JOB_KIND as TRICKPLAY_JOB_KIND, TrickplayGenerateReport, TrickplayPoolStatus, TrickplayService,
    TrickplayServiceError,
};
pub use user::{CreateUserParams, PinCheck, UpdateUserParams, UserListing, UserService};
pub use viewer::Viewer;
pub use webhook::{WebhookError, WebhookService};
