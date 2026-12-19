//! Mariner database layer: models, repositories, the single-writer actor, and
//! pool initialization/migrations.
//!
//! The leaf below core in the graph: repositories are `pub`, and core's re-export
//! allowlist is what limits which of them other crates can reach.

#![cfg_attr(test, allow(clippy::panic))]
pub mod db;
pub mod maintenance;
pub mod models;
pub mod profile;
pub mod token;
pub mod util;
pub mod write_actor;

#[cfg(any(test, feature = "test-utils"))]
pub mod test_support;

pub use db::{
    DbError, MIGRATOR, PoolConfig, init_event_pool, init_event_pool_with, init_pool, init_pool_with,
};
pub use profile::parse_stored_kind;
pub use token::TokenHash;
pub use util::{normalize_genre_name, now_secs};

pub use mariner_types::{
    ActivityFeedId, AlbumId, ArtistId, BackupId, CollectionId, CollectionItemId, CompanyId,
    DetectionMethod, DeviceId, DownloadId, DuplicateResolutionId, GenreId, ImageId, ItemId, JobId,
    JobRunId, JobStatus, LibraryId, LibraryType, MarkerKind, MarkerSource, MediaAudioTrackId,
    MediaItemCastId, MediaItemCompanyId, MediaItemCrewId, MediaItemGenreId, MediaMarkerId,
    MediaMetadataId, MediaTechnicalInfoId, MetadataOverrideId, PartyId, PersonId, PlaybackStateId,
    ProfileId, ProgressUnit, ProviderIdRowId, ProviderScoreRowId, ScheduledTaskId, SeasonId,
    SessionId, ShareTokenId, ShowId, SmartPlaylistId, SubtitleId, TaskRunId, TrailerId,
    TrickplayId, UserFavoriteId, UserId, WaitingReason, WebhookConfigId,
};
