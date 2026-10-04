//! Application services — the use-case layer between HTTP handlers and
//! repositories.
//!
//! Dependency direction: `api` → `services` → `models` (repositories).
//! Handlers coordinate requests and map results to DTOs; services implement
//! use cases, coordinate repositories, and own business rules. Each service
//! represents exactly one business capability.

pub mod browse;
pub mod cache_cleaner;
pub mod collection;
pub mod download;
pub mod enrichment;
pub mod error;
pub mod favorite;
pub mod genre;
pub mod hls;
pub mod home;
pub mod image;
pub mod library;
pub mod maintenance;
pub mod markers;
pub mod music;
pub mod overrides;
pub mod parental;
pub mod party;
pub mod person;
pub mod playback;
pub mod probe;
pub mod profile;
pub mod remux;
pub mod search;
pub mod share;
pub mod show;
pub mod smart_playlist;
pub mod stream;
pub mod subtitle;
pub mod transcode;
pub mod trickplay;

pub mod system;

pub mod auth;
pub mod user;

pub mod viewer;

pub mod activity_feed;
pub mod webhook;

pub mod access;

pub mod backup;
pub mod item;
pub mod schedule;
pub mod settings;

pub mod oidc;

pub use access::{
    assert_item_grant, assert_season_grant, assert_show_grant, can_access_library,
    granted_library_ids,
};
pub use activity_feed::{ActivityFeedError, ActivityFeedService};
pub use auth::AuthService;
pub use backup::{apply_pending_restore, BackupError, BackupService, RestoreAccepted};
pub use browse::{
    BrowseService, EnrichedItem, EpisodeArtSource, LibraryItem, PaginatedItemsResult,
    PaginatedLibraryResult, TechnicalInfoDetail, TvSeasonEntry, TvShowEntry,
};
pub use cache_cleaner::CacheCleaner;
pub use collection::{CollectionService, CollectionWithCount};
pub use download::{DownloadService, DownloadServiceError, ServedDownload};
pub use enrichment::{
    EnrichmentError, EnrichmentFailure, EnrichmentQueue, EnrichmentReport, EnrichmentService,
    EnrichmentTask, EnrichmentWorkerPool,
};
pub use error::ServiceError;
pub use favorite::FavoriteService;
pub use genre::{GenreService, GenreWithCount};
pub use hls::{
    HlsService, HlsServiceError, HlsSessionInfo, HlsSessionOptions, HlsSessionOwner,
    PlaybackRequest, StartedHlsSession,
};
pub use home::{HomeFeed, HomeRow, HomeService};
pub use image::{CachedImage, ImageResolution, ImageService, ImageServiceError};
pub use item::ItemService;
pub use library::guess_library_type;
pub use library::{DetectedFolder, LibraryService, LibraryWithCount, UpdateLibraryParams};
pub use maintenance::{run_all, ImageMaintenance, MaintenanceReport, MaintenanceTask};
pub use markers::{
    AnalysisSettings, EnqueueResult, ManualUpdate, MarkerAnalysisService, MarkerAnalysisState,
    MarkerPoolStatus, MarkerService, MarkerServiceError, MarkerTask, MarkerTimes, MarkerWorkerPool,
    StructuralConfig,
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
    ProbeBatchReport, ProbeFailure, ProbeInput, ProbeOutcome, ProbeService, ProbeTask,
    ProbeWorkerPool,
};
pub use profile::{PreferenceApplied, PreferenceValue, ProfileService};
pub use remux::{GrowingRemux, RemuxError, RemuxRunError, RemuxRunner, RemuxService, RemuxTarget};
pub use schedule::{ScheduleError, ScheduleService};
pub use search::{SearchResult, SearchService};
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
pub use transcode::{TranscodeProfile, TranscodeService};
pub use trickplay::{
    TrickplayGenerateReport, TrickplayPoolStatus, TrickplayService, TrickplayServiceError,
    TrickplayTask, TrickplayWorkerPool,
};
pub use user::{CreateUserParams, PinCheck, UpdateUserParams, UserService};
pub use viewer::Viewer;
pub use webhook::{WebhookError, WebhookService};
