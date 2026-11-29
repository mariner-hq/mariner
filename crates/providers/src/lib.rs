//! External content providers.
//!
//! Two provider families share one crate and one network/HTTP/pacing/error
//! framework:
//!
//! ## Metadata ([`providers`](crate::providers), [`traits`](crate::traits))
//!
//! - [`providers::TmdbProvider`] — The Movie Database (TMDb) v3 API
//! - [`providers::TvdbProvider`] — TVDb v4 API
//! - [`providers::MusicBrainzProvider`] — MusicBrainz API v2
//! - [`providers::ItunesProvider`] — iTunes Search API
//! - [`providers::WikipediaEnricher`] — Wikipedia/Wikidata field enrichment
//! - [`providers::StubProvider`] — canned in-memory data for testing
//! - [`providers::NotFoundProvider`] — always returns NotFound
//!
//! ## Subtitles ([`subtitles`])
//!
//! - [`subtitles::OpenSubtitlesProvider`] — OpenSubtitles REST v1
//! - [`subtitles::SubdlProvider`] — SubDL API v1
//! - [`subtitles::PodnapisiProvider`] — Podnapisi (unverified)
//!
//! Test doubles (`StubSubtitleProvider` / `NotFoundSubtitleProvider` /
//! `RecordingSubtitleProvider`) are gated behind the `test-utils` feature.

#![cfg_attr(test, allow(clippy::panic))]
pub mod error;
pub mod gateway;
pub mod http_client;
pub mod net_safety;
mod nfo;
mod pacing;
pub mod providers;
pub mod subtitles;
pub mod traits;
pub mod types;

pub use error::{GatewayError, ProviderError};
pub use gateway::Gateway;
pub use http_client::{build_http_client, HttpClient};
pub use nfo::{export, import, nfo_path_for, NfoError};
pub use pacing::RateLimiter;
pub use providers::{
    ItunesProvider, MusicBrainzProvider, NotFoundProvider, StubProvider, TmdbProvider,
    TvdbProvider, WikipediaEnricher,
};
pub use traits::{ArtworkFetcher, FieldEnricher, MatchProvider, RateLimit};
pub use types::{
    ArtworkResult, ParseProviderMediaTypeError, ProviderArtistCredit, ProviderCastMember,
    ProviderCompany, ProviderContentRating, ProviderCrewMember, ProviderEpisode, ProviderGenre,
    ProviderId, ProviderImage, ProviderKind, ProviderMediaType, ProviderMetadata, ProviderRemoteId,
    ProviderSearchResult, ProviderSeason, ProviderTrailer,
};
