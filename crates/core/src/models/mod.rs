//! Domain model types and repository functions mirroring the database schema.
//!
//! Each module under `models/` owns both the struct definition and every
//! typed async function (insert, find-by-x, update) for its table. No raw
//! `sqlx::query`/`sqlx::query_as` call lives outside these files.

pub mod activity_feed;
pub mod album;
pub mod artist;
pub mod collection;
pub mod download;
pub mod error;
pub mod favorite;
pub mod genre;
pub mod library;
pub mod media_item;
pub mod media_metadata;
pub mod metadata_override;
pub mod person;
pub mod playback_state;
pub mod session;
pub mod share_token;
pub mod smart_playlist;
pub mod subtitle;
pub mod technical_info;
pub mod trickplay;
pub mod tv_season;
pub mod tv_show;
pub mod user;
pub mod user_library;
pub mod webhook_config;

pub use activity_feed::ActivityFeedEntry;
pub use album::{Album, NewAlbum};
pub use artist::{Artist, NewArtist};
pub use collection::{Collection, CollectionItem, NewCollection, NewCollectionItem};
pub use download::Download;
pub use error::ModelError;
pub use favorite::UserFavorite;
pub use genre::{FindItemsByGenreParams, Genre, MediaItemGenre, NewGenre, NewMediaItemGenre};
pub use library::{Library, LibraryType, NewLibrary, PipelineStatus, ScanStatus};
pub use media_item::{
    FindByAlbumIdPaginated, FindByArtistIdPaginated, FindByGenrePaginated, FindByPersonPaginated,
    FindBySeasonIdPaginated, FindByShowIdPaginated, LinkToAlbumParams, LinkToSeasonParams,
    MediaItem, MediaItemWithLibrary, NewMediaItem, ScanPreload,
};
pub use media_metadata::{MediaMetadata, NewMediaMetadata, UpdateMediaMetadata};
pub use metadata_override::{
    EffectiveMetadata, MetadataOverride, NewMetadataOverride, OVERRIDE_FIELDS,
};
pub use person::{
    CastWithPerson, CrewWithPerson, MediaItemCast, MediaItemCrew, NewMediaItemCast,
    NewMediaItemCrew, NewPerson, Person, UncreditCastParams, UncreditCrewParams,
};
pub use playback_state::{PlaybackState, UpsertPlaybackState};
pub use session::{NewSession, Session};
pub use share_token::{NewShareToken, ShareScope, ShareToken};
pub use smart_playlist::{
    ComparisonOperator, EqualityOperator, GenreOperator, SmartPlaylist, SmartPlaylistRule,
    SmartPlaylistSort,
};
pub use subtitle::{NewSubtitle, Subtitle, SubtitleSource};
pub use technical_info::{MediaAudioTrack, MediaSubtitleTrack, MediaTechnicalInfo};
pub use trickplay::{TrickplayData, TrickplaySpriteResult};
pub use tv_season::{NewTvSeason, TvSeason};
pub use tv_show::{NewTvShow, TvShow};
pub use user::{NewUser, User};
pub use user_library::UserLibrary;
pub use webhook_config::{NewWebhookConfig, WebhookConfig};
