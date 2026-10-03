//! Mariner core: scanning, metadata, library domain model

pub mod config;
pub mod config_store;
pub mod event_subscribers;
pub mod events;
pub mod external;
pub mod hardware;
pub mod hls;

// Provider surface re-exported by name for the API and binary (ADR-073 §5):
// explicit type-level `pub use`, never a module or crate alias.
pub use mariner_providers::providers::{
    ItunesProvider, MusicBrainzProvider, NotFoundProvider, StubProvider, TmdbProvider,
    TvdbProvider, WikipediaEnricher,
};
pub use mariner_providers::traits::{ArtworkFetcher, FieldEnricher, MatchProvider};
pub use mariner_providers::{
    build_http_client, Gateway, GatewayError, HttpClient, NfoError, ProviderError,
    ProviderSearchResult,
};
pub mod models;
pub mod parental;
pub mod preferences;
pub mod probe;
pub mod profile;
pub mod scanner;
pub mod services;
pub mod subtitles;
pub mod system;
pub mod transcode;
pub mod trickplay;
pub mod util;
pub mod write_actor;

pub use mariner_types::TypeError;
pub use mariner_types::{
    ActivityFeedId, AlbumId, ArtistId, BackupId, CollectionId, CollectionItemId, CompanyId,
    DetectionMethod, DownloadId, GenreId, ImageId, ItemId, LibraryId, LibraryType, MarkerKind,
    MarkerSource, MediaAudioTrackId, MediaItemCastId, MediaItemCompanyId, MediaItemCrewId,
    MediaItemGenreId, MediaMarkerId, MediaMetadataId, MediaSubtitleTrackId, MediaTechnicalInfoId,
    MetadataOverrideId, PartyId, PersonId, PlaybackStateId, ProfileId, ProviderIdRowId,
    ScanScheduleId, SeasonId, SessionId, ShowId, SmartPlaylistId, SubtitleId, TrailerId,
    TrickplayId, UserFavoriteId, UserId, WebhookConfigId,
};
pub use parental::ContentRestriction;
pub use profile::{ProfileError, ProfileKind};
pub use services::{
    ActivityFeedError, ActivityFeedService, BrowseService, ByteRange, EnrichedItem,
    EnrichmentError, EnrichmentFailure, EnrichmentQueue, EnrichmentReport, EnrichmentService,
    GenreService, GenreWithCount, HlsService, HlsServiceError, HlsSessionInfo, LibraryItem,
    LibraryService, LibraryWithCount, MarkerAnalysisService, MarkerPoolStatus, MarkerService,
    MarkerServiceError, MarkerTask, MarkerTimes, MarkerWorkerPool, PaginatedItemsResult,
    PaginatedLibraryResult, ParseRangeResult, PartyActor, PartyControl, PartyError, PartyRegistry,
    PartyService, PartyState, PartySummary, PartyTransportView, PartyView, PersonService,
    PersonWithCount, PlaybackService, PositionUpdate, SearchService, ServiceError, StreamError,
    StreamMetadata, StreamService, SubtitleService, SubtitleServiceError, TranscodeProfile,
    TranscodeService, TrickplayPoolStatus, TrickplayService, TrickplayServiceError, TrickplayTask,
    TrickplayWorkerPool, TvSeasonEntry, TvShowEntry, Viewer, WebhookError, WebhookService,
};

/// Shared test helpers — in-memory SQLite pool with migrations, `now_secs()`, etc.
///
/// Available to external crates during testing by depending on `mariner-core`
/// with the `test-utils` feature enabled (typically in `[dev-dependencies]`).
#[cfg(any(test, feature = "test-utils"))]
pub mod test_support;
