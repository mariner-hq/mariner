//! Pluggable metadata provider trait and shared result types.
//!
//! This module defines [`MetadataProvider`], the common interface that every
//! metadata source implements. Callers (scanner, API handlers) accept
//! `Box<dyn MetadataProvider>` — they never depend on a concrete provider's
//! type, keeping the system additive per ADR-005.

use crate::models::LibraryType;
use async_trait::async_trait;
use std::fmt;
use thiserror::Error;

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors that can occur when querying a metadata provider.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// The requested item or query produced no results.
    #[error("not found: {0}")]
    NotFound(String),

    /// The query matched multiple equally-plausible results.
    #[error("ambiguous match: {0}")]
    AmbiguousMatch(String),

    /// The provider rejected the credentials (expired token, invalid API key, …).
    ///
    /// Callers that manage credential lifetime can distinguish this from other
    /// failures and trigger a re-authentication flow.
    #[error("invalid credentials: {0}")]
    InvalidCredentials(String),

    /// A generic provider-level failure (network, rate-limit, parsing, …).
    #[error("provider failure: {0}")]
    ProviderFailure(String),

    /// The provider is rate-limited and the caller should retry later.
    ///
    /// Distinct from [`ProviderError::ProviderFailure`] so callers can implement retry logic
    /// (backoff, queuing) without conflating transient overload with a genuine
    /// service error.
    #[error("rate limited: {0}")]
    RateLimited(String),
}

// ---------------------------------------------------------------------------
// Shared result types
// ---------------------------------------------------------------------------

/// A single candidate returned from a search query.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderSearchResult {
    /// Provider-specific identifier for use with [`MetadataProvider::fetch_details`].
    pub provider_id: String,
    /// Display title of the matched item.
    pub title: String,
    /// Release year, if known.
    pub year: Option<i64>,
    /// The type of media this result represents (e.g. "movie", "tv", "music").
    pub media_type: ProviderMediaType,
}

/// The media type classification for a provider result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderMediaType {
    /// Feature film / movie.
    Movie,
    /// Television series / episode.
    Tv,
    /// Music recording / album.
    Music,
    /// Other or unknown.
    Other(String),
}

impl fmt::Display for ProviderMediaType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Movie => write!(f, "movie"),
            Self::Tv => write!(f, "tv"),
            Self::Music => write!(f, "music"),
            Self::Other(s) => write!(f, "{s}"),
        }
    }
}

// `ParseProviderMediaTypeError` exists for symmetry — `FromStr` always
// succeeds today (unmatched strings fall through to `Other`), but a future
// stricter parser may use it.  No code outside this module constructs it yet.
/// Errors that can occur when parsing a [`ProviderMediaType`] from a string.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[error("invalid provider media type: {0}")]
pub struct ParseProviderMediaTypeError(pub String);

impl std::str::FromStr for ProviderMediaType {
    type Err = ParseProviderMediaTypeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "movie" => Ok(Self::Movie),
            "tv" => Ok(Self::Tv),
            "music" => Ok(Self::Music),
            other => Ok(Self::Other(other.to_string())),
        }
    }
}

/// Full metadata for a specific media item, independent of which provider produced it.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderMetadata {
    /// Provider-specific identifier for the item.
    pub provider_id: String,
    /// The title of the item.
    pub title: String,
    /// Release year, if known.
    pub year: Option<i64>,
    /// The type of media this metadata represents (movie, tv, music, …).
    pub media_type: ProviderMediaType,
    /// Runtime in minutes, if applicable.
    pub runtime: Option<i64>,
    /// A short synopsis or overview.
    pub overview: Option<String>,
    /// URL or reference to a poster / cover image.
    pub poster_url: Option<String>,
    /// The name of the provider that sourced this metadata (e.g. "stub").
    pub provider: String,
    /// Release date as an ISO 8601 string (e.g. "2010-07-16").
    pub release_date: Option<String>,
    /// Average user rating / vote score on the provider's platform.
    pub vote_average: Option<f64>,
    /// Number of votes the rating is based on.
    pub vote_count: Option<i64>,
    /// Content rating (e.g. "PG-13", "TV-MA") — free text, stored verbatim.
    /// No cross-provider/region normalization (MAR-023; filtering is MAR-034's job).
    pub content_rating: Option<String>,

    // ---- MAR-024: enrichment data ----
    /// Genre tags (empty vec when provider returns none).
    pub genres: Vec<ProviderGenre>,
    /// Cast credits (empty vec when provider returns none).
    pub cast: Vec<ProviderCastMember>,
    /// Crew credits (empty vec when provider returns none).
    pub crew: Vec<ProviderCrewMember>,
    /// TV seasons (empty vec for movies/music).
    pub seasons: Vec<ProviderSeason>,
    /// Music artist credits (empty vec for movies/TV).
    pub artist_credits: Vec<ProviderArtistCredit>,
}

// ---------------------------------------------------------------------------
// MAR-024: enrichment-specific result types
// ---------------------------------------------------------------------------

/// A genre tag returned by a provider (e.g. "Action", "Science Fiction").
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderGenre {
    /// Provider's internal genre ID (e.g. TMDb genre ID 28 = "Action").
    pub provider_id: Option<String>,
    /// Human-readable genre name.
    pub name: String,
}

/// A cast member credit returned by a provider.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderCastMember {
    /// Provider's internal person ID.
    pub provider_id: Option<String>,
    /// Actor/actress name.
    pub name: String,
    /// Character name played (None for self/non-character roles).
    pub character: Option<String>,
    /// Order in credits (0 = top billing). None if not reported.
    pub order: Option<i64>,
    /// Headshot/profile image URL.
    pub image_url: Option<String>,
}

/// A crew member credit returned by a provider.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderCrewMember {
    /// Provider's internal person ID.
    pub provider_id: Option<String>,
    /// Person's name.
    pub name: String,
    /// Job/role (e.g. "Director", "Writer", "Producer").
    pub job: String,
    /// Headshot/profile image URL.
    pub image_url: Option<String>,
}

/// A TV season returned by a provider's series details.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderSeason {
    /// Season number (1-based).
    pub season_number: i64,
    /// Number of episodes in the season.
    pub episode_count: Option<i64>,
    /// Provider's internal season ID.
    pub provider_id: Option<String>,
    /// Season name, if the provider supplies one (e.g. "The Final Season").
    pub name: Option<String>,
}

/// A music artist credit from a provider (e.g. MusicBrainz artist-credits).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderArtistCredit {
    /// Provider's internal artist ID (MusicBrainz MBID).
    pub provider_id: Option<String>,
    /// Artist name.
    pub name: String,
    /// Sort name (for alphabetic ordering).
    pub sort_name: Option<String>,
}

// ---------------------------------------------------------------------------
// Trait
// ---------------------------------------------------------------------------

/// A pluggable metadata provider that can search for and retrieve media metadata.
///
/// Implementations are expected to be stateless with respect to the trait
/// interface — configuration (API keys, base URLs, timeouts) belongs in the
/// concrete type's constructor, not in these methods.
///
/// All implementations must be [`Send`] + [`Sync`] so they can be used through
/// `Box<dyn MetadataProvider>` from concurrent async contexts.
#[async_trait]
pub trait MetadataProvider: Send + Sync {
    /// Search for media matching `query`, scoped to the given `media_type`.
    ///
    /// Returns a list of candidate matches. The caller is responsible for
    /// resolving ambiguities (e.g. asking the user, picking the first result).
    async fn search(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError>;

    /// Fetch full metadata for the item identified by `provider_id`.
    ///
    /// `provider_id` is a value previously returned from [`search`](Self::search).
    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError>;
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_provider_media_type_error_displays_correctly() {
        let err = ParseProviderMediaTypeError("invalid".into());
        assert_eq!(err.to_string(), "invalid provider media type: invalid");
    }

    #[test]
    fn parse_provider_media_type_from_str_known_values() {
        assert_eq!(
            "movie".parse::<ProviderMediaType>().unwrap(),
            ProviderMediaType::Movie
        );
        assert_eq!(
            "TV".parse::<ProviderMediaType>().unwrap(),
            ProviderMediaType::Tv
        );
        assert_eq!(
            "Music".parse::<ProviderMediaType>().unwrap(),
            ProviderMediaType::Music
        );
    }

    #[test]
    fn parse_provider_media_type_from_str_unknown_falls_to_other() {
        let result: ProviderMediaType = "podcast".parse().unwrap();
        assert_eq!(result, ProviderMediaType::Other("podcast".into()));
    }

    // ---- MAR-024: new enrichment types ----

    #[test]
    fn provider_genre_equality() {
        let a = ProviderGenre {
            provider_id: Some("28".into()),
            name: "Action".into(),
        };
        let b = ProviderGenre {
            provider_id: Some("28".into()),
            name: "Action".into(),
        };
        assert_eq!(a, b);
    }

    #[test]
    fn provider_cast_member_equality() {
        let a = ProviderCastMember {
            provider_id: Some("101".into()),
            name: "Jane Doe".into(),
            character: Some("Hero".into()),
            order: Some(0),
            image_url: None,
        };
        let b = a.clone();
        assert_eq!(a, b);
    }

    #[test]
    fn provider_crew_member_equality() {
        let a = ProviderCrewMember {
            provider_id: Some("201".into()),
            name: "Director Name".into(),
            job: "Director".into(),
            image_url: None,
        };
        let b = a.clone();
        assert_eq!(a, b);
    }

    #[test]
    fn provider_season_defaults() {
        let s = ProviderSeason {
            season_number: 1,
            episode_count: None,
            provider_id: None,
            name: None,
        };
        assert_eq!(s.season_number, 1);
        assert_eq!(s.episode_count, None);
    }

    #[test]
    fn provider_artist_credit_defaults() {
        let a = ProviderArtistCredit {
            provider_id: None,
            name: "Artist".into(),
            sort_name: None,
        };
        assert_eq!(a.name, "Artist");
    }

    #[test]
    fn provider_metadata_new_fields_default_to_empty() {
        let meta = ProviderMetadata {
            provider_id: "test".into(),
            title: "Test".into(),
            year: None,
            media_type: ProviderMediaType::Movie,
            runtime: None,
            overview: None,
            poster_url: None,
            provider: "test".into(),
            release_date: None,
            vote_average: None,
            vote_count: None,
            content_rating: None,
            genres: vec![],
            cast: vec![],
            crew: vec![],
            seasons: vec![],
            artist_credits: vec![],
        };
        assert!(meta.genres.is_empty());
        assert!(meta.cast.is_empty());
        assert!(meta.crew.is_empty());
        assert!(meta.seasons.is_empty());
        assert!(meta.artist_credits.is_empty());
    }
}
