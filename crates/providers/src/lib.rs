//! External content providers: metadata ([`providers`], [`traits`]) and
//! subtitles ([`subtitles`]), sharing one HTTP/pacing/error framework.
//!
//! Subtitle test doubles are gated behind the `test-utils` feature.

#![cfg_attr(test, allow(clippy::panic))]
pub mod error;
pub mod gateway;
pub mod http_client;
mod inventory;
pub mod net_safety;
mod nfo;
mod pacing;
pub mod providers;
pub mod subtitles;
pub mod traits;
pub mod types;

pub use error::{GatewayError, ProviderError};
pub use gateway::{Gateway, ProviderCooldownRegistry};
pub use http_client::{HttpClient, build_http_client};
pub use nfo::{NfoError, export, import, nfo_path_for};
pub use pacing::{ProviderPacerRegistry, RateLimiter};
pub use providers::{
    ItunesProvider, MusicBrainzProvider, NotFoundProvider, StubProvider, TmdbProvider,
    TvdbProvider, TvmazeProvider, WikipediaEnricher, keyless_match_provider,
};
pub use traits::{ArtworkFetcher, FieldEnricher, MatchProvider, RateLimit};
pub use types::{
    ArtworkResult, ParseProviderMediaTypeError, ProviderAlternateTitle, ProviderArtistCredit,
    ProviderCastMember, ProviderCompany, ProviderContentRating, ProviderCrewMember,
    ProviderEpisode, ProviderGenre, ProviderId, ProviderImage, ProviderKind, ProviderMediaType,
    ProviderMetadata, ProviderRemoteId, ProviderSearchResult, ProviderSeason, ProviderTrailer,
    ProviderTranslation,
};
