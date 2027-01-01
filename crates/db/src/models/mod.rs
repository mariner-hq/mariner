//! Domain models and repository functions mirroring the database schema.
//!
//! Each module owns its table's struct and every typed async query against it —
//! no raw `sqlx::query` lives outside these files.

pub mod activity_feed;
pub mod album;
pub mod alternate_title;
pub mod app_setting;
pub mod artist;
pub mod backup;
pub mod browse_query;
pub mod collection;
pub mod company;
pub mod device;
pub mod download;
pub mod duplicate_resolution;
pub mod error;
pub mod favorite;
pub mod genre;
pub mod installation;
pub mod job;
pub mod library;
pub mod marker_analysis;
pub mod media_image;
pub mod media_item;
pub mod media_marker;
pub mod media_metadata;
pub mod metadata_override;
pub mod metadata_refresh_state;
pub mod metadata_translation;
pub mod pending_metadata;
pub mod person;
pub mod person_translation;
pub mod playback_state;
pub mod probe_state;
pub mod profile;
pub mod profile_preference;
pub mod provider_id;
pub mod provider_score;
pub mod scheduled_task;
pub mod session;
pub mod share_token;
pub mod smart_playlist;
pub mod subtitle;
pub mod technical_info;
pub mod theme;
pub mod trailer;
pub mod trickplay;
pub mod tv_season;
pub mod tv_show;
pub mod user;
pub mod user_library;
pub mod webhook_config;

pub use activity_feed::ActivityFeedEntry;
pub use album::{Album, NewAlbum};
pub use alternate_title::AlternateTitle;
pub use app_setting::AppSetting;
pub use artist::{Artist, NewArtist};
pub use backup::Backup;
pub use browse_query::{
    BrowseCursor, BrowseQuery, BrowseScope, Conjunction, CursorValue, FilterField, FilterNode,
    FilterOperator, FilterValue, MAX_FILTER_CHILDREN, MAX_FILTER_DEPTH, SortDirection, SortField,
    SortKey, parse_sort_key, validate_filter_node,
};
pub use collection::{Collection, CollectionItem, NewCollection, NewCollectionItem};
pub use company::{Company, MediaItemCompany, NewCompany, NewMediaItemCompany};
pub use device::{Device, DeviceWithCounts, DeviceWithUser, NewDevice};
pub use download::{Download, DownloadWithUser, NewDownload};
pub use duplicate_resolution::{DuplicateAction, DuplicateResolution};
pub use error::ModelError;
pub use favorite::UserFavorite;
pub use genre::{
    FindItemsByGenreParams, Genre, GenreArtwork, MediaItemGenre, NewGenre, NewMediaItemGenre,
};
pub use job::{
    Job, JobFilter, JobListRow, JobProgress, JobRun, NewJob, NewJobRun, QueuedStats,
    ScanProbeJobRef,
};
pub use library::{Library, LibraryType, NewLibrary, PipelineStatus, ScanStatus};
pub use marker_analysis::{AnalysisStatus, AttemptCountOp, FailedAnalysisRow, MarkerAnalysis};
pub use media_image::MediaImage;
pub use media_item::{
    DuplicateGroup, DuplicateItem, FindByAlbumIdPaginated, FindByArtistIdPaginated,
    FindByGenrePaginated, FindByPersonPaginated, FindBySeasonIdPaginated, FindByShowIdPaginated,
    HealthItem, InsertedMediaItem, LinkToAlbumParams, LinkToSeasonParams, MediaItem,
    MediaItemWithLibrary, NewMediaItem, NewScanCollision, RelinkCandidate, RelinkMediaItem,
    ResultKind, ScanCollisionView, ScanItemUpdate, ScanPreload, SearchMatch,
};
pub use media_marker::{DetectionMethod, MarkerKind, MarkerSource, MediaMarker, NewMarker};
pub use media_metadata::{MediaMetadata, NewMediaMetadata, UpdateMediaMetadata};
pub use metadata_override::{
    EffectiveMetadata, MetadataOverride, NewMetadataOverride, OVERRIDE_FIELDS,
};
pub use metadata_refresh_state::{
    DueRefreshTarget, MetadataRefreshState, RefreshEntityType, RefreshProviderStats,
};
pub use metadata_translation::{TranslationMap, localized_value};
pub use pending_metadata::{PendingBucket, PendingKind, PendingMetadataFilter, PendingMetadataRow};
pub use person::{
    AggregatedCast, AggregatedCrew, CastWithPerson, CrewWithPerson, MediaItemCast, MediaItemCrew,
    NewMediaItemCast, NewMediaItemCrew, NewPerson, Person, PersonSort, UncreditCastParams,
    UncreditCrewParams,
};
pub use playback_state::{
    AdminUserWatchStats, CompletionUpdate, LibraryWatchStat, MonthlyWatchStat, PlaybackState,
    TopWatchedTitle, UpsertPlaybackState, UserWatchStats,
};
pub use probe_state::{MediaProbeState, ProbeState};
pub use profile::{NewProfile, Profile, UpdateAdminProfile, UpdateProfile};
pub use profile_preference::ProfilePreference;
pub use provider_id::{NewProviderId, ProviderId, ProviderIdEntity};
pub use provider_score::{NewProviderScore, ProviderScore, ScoreEntity, ScoreMetric, ScoreSample};
pub use scheduled_task::{
    NewScheduledTask, NewTaskRun, RunOutcome, ScheduleSpec, ScheduledTask, TaskRun,
};
pub use session::{NewSession, Session, SessionWithUser};
pub use share_token::{NewShareToken, ShareScope, ShareToken};
pub use smart_playlist::{NewSmartPlaylist, SmartPlaylist};
pub use subtitle::{NewSubtitle, Subtitle, SubtitleSource};
pub use technical_info::{MediaAudioTrack, MediaTechnicalInfo};
pub use trailer::Trailer;
pub use trickplay::{TrickplayData, TrickplaySpriteResult};
pub use tv_season::{NewTvSeason, TvSeason};
pub use tv_show::{NewTvShow, ShowHealthItem, ShowMetadataGaps, TvShow};
pub use user::{NewUser, User, UserIdentity};
pub use user_library::UserLibrary;
pub use webhook_config::{NewWebhookConfig, WebhookConfig};
