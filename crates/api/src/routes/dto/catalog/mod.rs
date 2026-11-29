//! Catalog response DTOs: items, shows, seasons, people, genres, collections,
//! music, artwork, search, home feed, metadata overrides, markers, and metadata
//! health. Split into cohesive submodules; the parent re-exports every type so
//! `dto::catalog::*` call sites stay unchanged.

use super::*;

use mariner_core::Album;
use mariner_core::Artist;
use mariner_core::Collection;
use mariner_core::ItemId;
use mariner_core::Library;
use mariner_core::MediaImage;
use mariner_core::MediaItem;
use mariner_core::MediaMetadata;
use mariner_core::Person;
use mariner_core::PersonId;
use mariner_core::SmartPlaylist;
use mariner_core::Trailer;
use mariner_core::TvSeason;
use mariner_core::TvShow;
use mariner_core::services::collection::CollectionWithCount;
use mariner_core::services::{
    DetectedFolder, EnrichedItem, EpisodeArtSource, HomeFeed, LibraryItem, PaginatedItemsResult,
    PaginatedLibraryResult, SearchResult, TvSeasonEntry, TvShowEntry,
};
use mariner_core::{AggregatedCast, AggregatedCrew, CastWithPerson, CrewWithPerson};
use mariner_core::{Company, FilterNode, Genre, GenreArtwork};
use mariner_core::{EffectiveMetadata, MetadataOverride};
use serde::Deserialize;
use serde::Serialize;
use utoipa::ToSchema;

mod collections;
mod credits;
mod genres;
mod health;
mod home;
mod images;
mod items;
mod libraries;
mod markers;
mod music;
mod overrides;
mod people;
mod search;
mod shows;
mod smart_playlists;

pub use collections::*;
pub use credits::*;
pub use genres::*;
pub use health::*;
pub use home::*;
pub use images::*;
pub use items::*;
pub use libraries::*;
pub use markers::*;
pub use music::*;
pub use overrides::*;
pub use people::*;
pub use search::*;
pub use shows::*;
pub use smart_playlists::*;
