//! Metadata provider interface and shared types.
//!
//! Per ADR-005, every metadata source implements one common
//! [`MetadataProvider`] trait. This module defines that trait, along with the
//! shared result types ([`ProviderSearchResult`], [`ProviderMetadata`]) and
//! error type ([`ProviderError`]) that all providers share.
//!
//! Real provider implementations:
//!
//! - [`TmdbProvider`] — The Movie Database (TMDb) v3 API
//! - [`TvdbProvider`] — TVDb v4 API
//! - [`MusicBrainzProvider`] — MusicBrainz API v2 (music metadata)
//! - [`StubProvider`] — canned in-memory data for testing

mod http_client;
mod musicbrainz;
mod nfo;
mod not_found;
mod provider;
mod stub;
mod tmdb;
mod tvdb;

pub use http_client::{build_http_client, HttpClient};
pub use musicbrainz::MusicBrainzProvider;
pub use nfo::{export, import, nfo_path_for, NfoError};
pub use not_found::NotFoundProvider;
pub use provider::{
    MetadataProvider, ParseProviderMediaTypeError, ProviderArtistCredit, ProviderCastMember,
    ProviderCrewMember, ProviderError, ProviderGenre, ProviderMediaType, ProviderMetadata,
    ProviderSearchResult, ProviderSeason,
};
pub use stub::StubProvider;
pub use tmdb::TmdbProvider;
pub use tvdb::TvdbProvider;
