#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Shared test helpers for model repository tests.
//!
//! Provides an in-memory SQLite pool with migrations applied,
//! so each model-file test module can get a ready-to-use pool
//! without duplicating the setup boilerplate.
//!
//! # Entity factories
//!
//! Every test that needs a library, media item, or other domain entity should
//! use the factory functions below instead of constructing `NewLibrary` /
//! `NewMediaItem` /... by hand. When a schema field is added, only the
//! factory changes — no test call site needs updating.

use sqlx::SqlitePool;

// ---------------------------------------------------------------------------
// Entity factories — canonical test-data constructors
// ---------------------------------------------------------------------------

use crate::models::ModelError;
use crate::models::activity_feed::NewActivityFeedEntry;
use crate::models::media_metadata::UpsertMetadata;
use crate::models::smart_playlist::NewSmartPlaylist;
use crate::models::{
    ActivityFeedEntry, Album, Artist, Collection, Company, Genre, Library, LibraryType,
    LinkToAlbumParams, LinkToSeasonParams, MediaItem, MediaItemCast, MediaItemCrew, MediaItemGenre,
    MediaMetadata, MetadataOverride, NewAlbum, NewArtist, NewCollection, NewGenre, NewLibrary,
    NewMediaItem, NewMediaItemCast, NewMediaItemCrew, NewMediaItemGenre, NewMediaMetadata,
    NewMetadataOverride, NewPerson, NewSession, NewShareToken, NewSubtitle, NewTvSeason, NewTvShow,
    NewUser, NewWebhookConfig, Person, PlaybackState, Session, ShareScope, ShareToken,
    SmartPlaylist, Subtitle, SubtitleSource, TvSeason, TvShow, UncreditCastParams,
    UncreditCrewParams, UpdateMediaMetadata, UpsertPlaybackState, User, UserFavorite,
    WebhookConfig, activity_feed, collection, favorite, library, media_item, media_metadata,
    metadata_override, playback_state, session, share_token, smart_playlist, subtitle, tv_season,
    user, webhook_config,
};
use crate::write_actor::{SqlValue, TableName, WritePriority};
use crate::{
    ActivityFeedId, AlbumId, ArtistId, CompanyId, GenreId, ImageId, ItemId, LibraryId,
    MediaItemCastId, MediaItemCompanyId, MediaItemCrewId, MediaItemGenreId, MediaMetadataId,
    PersonId, SeasonId, ShowId, UserId, WebhookConfigId,
};

mod actor_write;
mod artwork;
mod collections;
mod identity;
mod libraries;
mod media_items;
mod metadata;
mod music;
mod ops;
mod people;
mod playback;
mod pool;
mod smart_playlists;
mod subtitles;
mod taxonomy;
mod time;
mod tv;

pub use actor_write::*;
pub use artwork::*;
pub use collections::*;
pub use identity::*;
pub use libraries::*;
pub use media_items::*;
pub use metadata::*;
pub use music::*;
pub use ops::*;
pub use people::*;
pub use playback::*;
pub use pool::*;
pub use smart_playlists::*;
pub use subtitles::*;
pub use taxonomy::*;
pub use time::*;
pub use tv::*;
