//! Mariner core: scanning, metadata, library domain model

#![cfg_attr(test, allow(clippy::panic))]
/// Maximum simultaneous read-pool queries any single request path may hold.
///
/// The pool itself is sized in [`mariner_db::PoolConfig`] (default four); this
/// is the per-request budget that keeps a page from checking out the whole
/// pool. Fan-out sites above this must be batched or serialised.
pub const MAX_CONCURRENT_READS_PER_REQUEST: usize = 2;

pub mod config;

/// Binary-only boot surface. `api` must never reference this.
pub mod boot {
    pub use crate::external::check_external_tools;
    pub use mariner_db::maintenance::{checkpoint_wal, quick_check};
    pub use mariner_db::models::app_setting;
    pub use mariner_db::write_actor::WriteActor;
    pub use mariner_db::{
        DbError, MIGRATOR, PoolConfig, init_event_pool, init_event_pool_with, init_pool,
        init_pool_with,
    };
}
pub use config::store as config_store;
/// Cheap DB liveness probe for readiness routes (API-visible, not binary-only).
pub use mariner_db::maintenance::ping;
#[cfg(test)]
mod db_init_tests;
pub mod events;
#[cfg(test)]
mod library_write_safety_tests;
pub mod metrics;
pub use events::subscribers as event_subscribers;
pub use system::external;
#[cfg(feature = "telemetry")]
pub mod telemetry;

// Provider surface re-exported by name for the API and binary:
// explicit type-level `pub use`, never a module or crate alias.
pub use mariner_providers::providers::{
    ItunesProvider, MusicBrainzProvider, NotFoundProvider, StubProvider, TmdbProvider,
    TvdbProvider, WikipediaEnricher,
};
pub use mariner_providers::subtitles::{
    OpenSubtitlesProvider, PodnapisiProvider, SubdlProvider, SubtitleCandidate, SubtitleGateway,
    SubtitleGatewayError, SubtitleProvider, SubtitleProviderError,
};
pub use mariner_providers::traits::{ArtworkFetcher, FieldEnricher, MatchProvider};
pub use mariner_providers::{
    Gateway, GatewayError, HttpClient, NfoError, ProviderError, ProviderSearchResult,
    build_http_client,
};
// Database surface re-exported by name for the API and binary.
pub use mariner_db::models::{
    ActivityFeedEntry, AdminUserWatchStats, Album, AnalysisStatus, AppSetting, Artist,
    AttemptCountOp, Backup, BrowseCursor, BrowseQuery, BrowseScope, CastWithPerson, Collection,
    CollectionItem, Company, Conjunction, CrewWithPerson, CursorValue, Device, DeviceWithCounts,
    DeviceWithUser, Download, DownloadWithUser, DuplicateAction, DuplicateGroup, DuplicateItem,
    DuplicateResolution, EffectiveMetadata, FilterField, FilterNode, FilterOperator, FilterValue,
    FindByAlbumIdPaginated, FindByArtistIdPaginated, FindByGenrePaginated, FindByPersonPaginated,
    FindBySeasonIdPaginated, FindByShowIdPaginated, FindItemsByGenreParams, Genre, GenreArtwork,
    Job, JobFilter, JobListRow, JobRun, Library, LibraryWatchStat, LinkToAlbumParams,
    LinkToSeasonParams, MAX_FILTER_CHILDREN, MAX_FILTER_DEPTH, MarkerAnalysis, MediaAudioTrack,
    MediaImage, MediaItem, MediaItemCast, MediaItemCompany, MediaItemCrew, MediaItemGenre,
    MediaItemWithLibrary, MediaMarker, MediaMetadata, MediaTechnicalInfo, MetadataOverride,
    ModelError, MonthlyWatchStat, NewAlbum, NewArtist, NewCollection, NewCollectionItem,
    NewCompany, NewGenre, NewLibrary, NewMarker, NewMediaItem, NewMediaItemCast,
    NewMediaItemCompany, NewMediaItemCrew, NewMediaItemGenre, NewMediaMetadata,
    NewMetadataOverride, NewPerson, NewProfile, NewProviderId, NewSession, NewShareToken,
    NewSmartPlaylist, NewSubtitle, NewTvSeason, NewTvShow, NewUser, NewWebhookConfig,
    OVERRIDE_FIELDS, Person, PipelineStatus, PlaybackState, Profile, ProfilePreference, ProviderId,
    ProviderIdEntity, ResultKind, ScanPreload, ScanStatus, SearchMatch, Session, SessionWithUser,
    ShareScope, ShareToken, SmartPlaylist, SortDirection, SortField, SortKey, Subtitle,
    SubtitleSource, TopWatchedTitle, Trailer, TrickplayData, TrickplaySpriteResult, TvSeason,
    TvShow, UncreditCastParams, UncreditCrewParams, UpdateAdminProfile, UpdateMediaMetadata,
    UpdateProfile, UpsertPlaybackState, User, UserFavorite, UserLibrary, UserWatchStats,
    WebhookConfig, validate_filter_node,
};
pub use mariner_db::models::{
    AggregatedCast, AggregatedCrew, FailedAnalysisRow, HealthItem, NewDownload, PersonSort,
    ShowHealthItem, ShowMetadataGaps, parse_sort_key,
};
pub use mariner_db::models::{
    NewScheduledTask, NewTaskRun, RunOutcome, ScheduleSpec, ScheduledTask, TaskRun,
};
pub use mariner_db::write_actor::{
    SqlValue, TableName, WriteActorHandle, WriteCommand, WriteError, WritePriority,
};
// Test-only module facades for seeding/querying repositories.
#[cfg(any(test, feature = "test-utils"))]
pub use mariner_db::{models, write_actor};
// Test-only flat facade of the model surface, so existing `mariner_core::models::X`
// style seeding keeps working without exposing it in production.
#[cfg(any(test, feature = "test-utils"))]
pub use mariner_db::models::*;
pub mod parental;
pub mod profile;
pub use profile::preferences;
pub mod scanner;
pub mod services;
pub mod shutdown;
pub mod system;
pub mod util;

// Media process-layer surface re-exported by name for the API and binary
//  explicit type-level `pub use`, never a module/crate alias.
pub use mariner_media::config::{
    HardwareAccelSelection, HardwareConfig, HlsConfig, RemuxConfig, SubtitlesConfig,
    TrickplayConfig,
};
pub use mariner_media::hardware::{
    AUTO_DETECT_CANDIDATES, AccelPlan, LadderEncoder, Mechanism, OutputCodec, accel_plan,
    decode_probe_plan, detect_devices, h264_encoder, h264_encoder_for, ladder_encoder_for,
    ladder_encoder_for_mechanism, probe_codec_decode, probe_h264_decode, probe_ladder_encoder,
    vaapi_device,
};
pub use mariner_media::hls::RenditionTier;
pub use mariner_media::hls::touch_session_dir;
pub use mariner_media::probe::{
    ProbedAudioTrack, ProbedChapter, ProbedSubtitleTrack, ProbedTechnicalInfo,
};
#[cfg(any(test, feature = "test-utils"))]
pub use mariner_media::subtitles::RecordingSubtitleRunner;
pub use mariner_media::subtitles::{ProbedSubtitleStream, SubtitleError};
pub use mariner_media::transcode::{FfmpegRunner, TranscodeError, TranscodeSession};
pub use mariner_media::trickplay::{
    FFMPEG, FfmpegTrickplayRunner, HwAccel, TrickplayError, TrickplayRunner,
};

pub use config_store::TrickplayConfigOverrides;
pub use mariner_types::TypeError;
pub use mariner_types::{
    ActivityFeedId, AlbumId, ArtistId, BackupId, CollectionId, CollectionItemId, CompanyId,
    DetectionMethod, DeviceId, DomainEventName, DownloadId, GenreId, ImageId, ItemId, JobId,
    JobRunId, JobStatus, LibraryId, LibraryType, MarkerKind, MarkerSource, MediaAudioTrackId,
    MediaItemCastId, MediaItemCompanyId, MediaItemCrewId, MediaItemGenreId, MediaMarkerId,
    MediaMetadataId, MediaTechnicalInfoId, MetadataOverrideId, PartyEventName, PartyId, PersonId,
    PlaybackStateId, PresenceEventName, ProfileId, ProgressUnit, ProviderIdRowId, ScheduledTaskId,
    SeasonId, SessionId, ShowId, SmartPlaylistId, SubtitleId, TaskRunId, TrailerId, TrickplayId,
    UserFavoriteId, UserId, WaitingReason, WebhookConfigId,
};
pub use parental::ContentRestriction;
pub use profile::{ProfileError, ProfileKind};
pub use services::{
    ActivityFeedError, ActivityFeedService, BrowseService, ByteRange, EnrichedItem,
    EnrichmentError, EnrichmentFailure, EnrichmentQueue, EnrichmentReport, EnrichmentService,
    GenreService, GenreWithCount, HlsService, HlsServiceError, HlsSessionInfo, LibraryItem,
    LibraryService, LibraryWithCount, MarkerAnalysisService, MarkerPoolStatus, MarkerService,
    MarkerServiceError, MarkerTimes, PaginatedItemsResult, PaginatedLibraryResult,
    ParseRangeResult, PartyActor, PartyControl, PartyError, PartyRegistry, PartyService,
    PartyState, PartySummary, PartyTransportView, PartyView, PersonService, PersonWithCount,
    PlaybackService, PositionUpdate, ScanSchedule, SearchService, ServiceError, StreamError,
    StreamMetadata, StreamService, SubtitleService, SubtitleServiceError, TranscodeProfile,
    TranscodeService, TrickplayPoolStatus, TrickplayService, TrickplayServiceError, TvSeasonEntry,
    TvShowEntry, Viewer, WebhookError, WebhookService,
};

/// Shared test helpers — in-memory SQLite pool with migrations, `now_secs`, etc.
///
/// Available to external crates during testing by depending on `mariner-core`
/// with the `test-utils` feature enabled (typically in `[dev-dependencies]`).
#[cfg(any(test, feature = "test-utils"))]
pub mod test_support;
