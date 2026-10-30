//! Shared types for metadata provider operations.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

// ---------------------------------------------------------------------------
// Provider identifiers
// ---------------------------------------------------------------------------

/// Identifies which external provider a metadata record came from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    Tmdb,
    Tvdb,
    #[serde(rename = "musicbrainz")]
    MusicBrainz,
    Itunes,
    Wikipedia,
}

/// The capability kind of a provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// Performs search + detail fetching (match → fetch).
    Match,
    /// Adds enrichment fields to existing metadata.
    FieldEnricher,
    /// Fetches artwork / images for a matched item.
    ArtworkFetcher,
}

impl ProviderId {
    /// Returns the default [`ProviderKind`] for this provider ID.
    ///
    /// Wikipedia is the only provider whose primary role is enrichment
    /// rather than matching.
    pub fn default_kind(&self) -> ProviderKind {
        match self {
            Self::Wikipedia => ProviderKind::FieldEnricher,
            _ => ProviderKind::Match,
        }
    }
}

// ---------------------------------------------------------------------------
// Search result types
// ---------------------------------------------------------------------------

/// A single candidate returned from a search query.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderSearchResult {
    /// Provider-specific identifier for use with [`MatchProvider::fetch_details`].
    pub provider_id: String,
    /// Display title of the matched item.
    pub title: String,
    /// Release year, if known.
    pub year: Option<i64>,
    /// The type of media this result represents (e.g. "movie", "tv", "music").
    pub media_type: ProviderMediaType,
}

/// A provider search hit with the optional display fields the provider
/// already returns in its search payload (synopsis + artwork).
///
/// `ProviderSearchResult` stays provider-agnostic; this richer shape lets the
/// request explorer render title/year/description/poster in one search request
/// without fetching details for every candidate. The default provider
/// implementation builds it from `search` with no extras.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderSearchHit {
    pub result: ProviderSearchResult,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    /// Alternate-language titles the provider exposes on its search payload
    /// (e.g. TMDb `original_title`/`original_name`). Used only for
    /// cross-provider dedupe — never shown in the UI.
    pub alternate_titles: Vec<String>,
}

impl From<ProviderSearchResult> for ProviderSearchHit {
    fn from(result: ProviderSearchResult) -> Self {
        Self {
            result,
            overview: None,
            poster_url: None,
            alternate_titles: Vec::new(),
        }
    }
}

/// A search hit tagged with the provider that returned it.
///
/// `ProviderSearchResult` deliberately stays provider-agnostic (every
/// provider builds one). The gateway's meta-search needs provenance so a
/// caller can fetch details from the right provider and the UI can show the
/// source. This is the gateway-level candidate, never a provider return type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCandidate {
    /// Provider display name (lowercase, e.g. `"tmdb"`).
    pub provider: String,
    /// Provider-specific id, including its media-type prefix where the
    /// provider uses one (e.g. `tmdb-movie-27205`).
    pub provider_id: String,
    /// Display title of the matched item.
    pub title: String,
    /// Release year, if known.
    pub year: Option<i64>,
    /// The media type this result represents.
    pub media_type: ProviderMediaType,
    /// Short synopsis from the provider's search payload, when available.
    pub overview: Option<String>,
    /// Poster/artwork URL from the provider's search payload, when available.
    pub poster_url: Option<String>,
    /// Alternate-language titles used for cross-provider dedupe.
    pub title_aliases: Vec<String>,
}

/// The media type classification for a provider result.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ProviderMediaType {
    /// Feature film / movie.
    #[default]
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

/// Errors that can occur when parsing a [`ProviderMediaType`] from a string.
///
/// `FromStr` always succeeds today (unmatched strings fall through to `Other`),
/// but a future stricter parser may use this.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[error("invalid provider media type: {0}")]
pub struct ParseProviderMediaTypeError(pub String);

impl FromStr for ProviderMediaType {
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

// ---------------------------------------------------------------------------
// Metadata result types
// ---------------------------------------------------------------------------

/// Full metadata for a specific media item, independent of which provider produced it.
#[derive(Debug, Clone, PartialEq, Default)]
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
    /// No cross-provider/region normalization; filtering is a separate concern.
    pub content_rating: Option<String>,

    // ---- enrichment data ----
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

    // ---- extended fields ----
    /// Cross-provider ids (e.g. imdb/eidr/tvdb/TheMovieDB.com) — the key to the
    /// multiprovider `provider_ids` registry.
    pub remote_ids: Vec<ProviderRemoteId>,
    /// Production companies / studios.
    pub companies: Vec<ProviderCompany>,
    /// Country / region-scoped content ratings.
    pub content_ratings: Vec<ProviderContentRating>,
    /// Broadcast / streaming networks (TV).
    pub networks: Vec<ProviderCompany>,
    /// Show/movie status (e.g. "Ended", "Returning Series", "Released", "In Production").
    pub status: Option<String>,
    /// Original language (BCP 47-ish code, e.g. "en").
    pub original_language: Option<String>,
    /// Country of origin (e.g. "usa", "US").
    pub original_country: Option<String>,
    /// First air / release date (ISO). Alias of `release_date` for TV.
    pub first_aired: Option<String>,
    /// Last air date (ISO) — TV only.
    pub last_aired: Option<String>,
    /// Next air date (ISO) — TV only.
    pub next_aired: Option<String>,
    /// Average runtime in minutes (TVDb `averageRuntime` / TMDb `episode_run_time[0]`).
    pub average_runtime: Option<i64>,
    /// Provider slug / canonic label.
    pub slug: Option<String>,
    /// Provider popularity/score signal (TVDb `score` / TMDb `popularity`).
    pub score: Option<f64>,
    /// Tagline (primarily movies).
    pub tagline: Option<String>,
    /// Movie budget (movie only).
    pub budget: Option<i64>,
    /// Movie revenue (movie only).
    pub revenue: Option<i64>,
    /// Trailer / video links (movies and shows).
    pub trailers: Vec<ProviderTrailer>,
    /// Artwork / image variants (posters, backdrops, banners).
    pub images: Vec<ProviderImage>,
}

// ---------------------------------------------------------------------------
// enrichment-specific result types
// ---------------------------------------------------------------------------

/// A genre tag returned by a provider (e.g. "Action", "Science Fiction").
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderGenre {
    /// Provider's internal genre ID (e.g. TMDb genre ID 28 = "Action").
    pub provider_id: Option<String>,
    /// Human-readable genre name.
    pub name: String,
    /// Cross-provider ids for this genre, when the provider returns them
    /// (rare — TMDb and TVDb use different genre numberings, so usually empty).
    pub remote_ids: Vec<ProviderRemoteId>,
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
    /// Cross-provider ids for this person (the IMDb bridge — e.g. from TVDb
    /// `/people/{id}/extended` or TMDB `/person/{id}`). Used to reconcile the
    /// same human across providers.
    pub remote_ids: Vec<ProviderRemoteId>,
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
    /// Cross-provider ids for this person (the IMDb bridge). See [`ProviderCastMember::remote_ids`].
    pub remote_ids: Vec<ProviderRemoteId>,
}

/// A TV season returned by a provider's series details.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProviderSeason {
    /// Season number (1-based).
    pub season_number: i64,
    /// Number of episodes in the season.
    pub episode_count: Option<i64>,
    /// Provider's internal season ID.
    pub provider_id: Option<String>,
    /// Season name, if the provider supplies one (e.g. "The Final Season").
    pub name: Option<String>,
    /// Season poster image URL, if the provider supplies one.
    pub poster_url: Option<String>,
    /// Season overview / synopsis, if the provider supplies one.
    pub overview: Option<String>,
    /// Season air date (ISO) — TMDb `season.air_date`.
    pub air_date: Option<String>,
    /// Season year — TVDb `season.year`.
    pub year: Option<i64>,
    /// This season's episodes (populated for TV shows when the provider returns them).
    pub episodes: Vec<ProviderEpisode>,
    /// Cross-provider ids for the season (rarely present; keep when returned).
    pub remote_ids: Vec<ProviderRemoteId>,
    /// Season-level trailers/videos (TVDb `SeasonExtendedRecord.trailers`, TMDb
    /// `tv/{id}/season/{n}?append_to_response=videos`). Seasons are first-class:
    /// they get the same trailer capture as shows and episodes.
    pub trailers: Vec<ProviderTrailer>,
}

/// A remote / cross-provider id (TVDb `remoteIds`, TMDb `external_ids`).
/// This is the bridge the multiprovider `provider_ids` registry is built on:
/// the same IMDb (`tt…`) or TVDb/TMDb id seen from multiple providers proves
/// the entities are one and the same.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProviderRemoteId {
    /// The id source, e.g. "imdb", "eidr", "tvdb", "tmdb", "TheMovieDB.com".
    /// TVDb calls this `sourceName`.
    pub source: String,
    /// The remote id string, e.g. "tt0903747", "1399", "10.5240/C1B5-…".
    pub id: String,
}

/// A single TV episode within a season.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProviderEpisode {
    /// Season number the episode belongs to.
    pub season_number: i64,
    /// The episode's position within its season.
    pub episode_number: i64,
    /// Episode title.
    pub name: Option<String>,
    /// Episode synopsis.
    pub overview: Option<String>,
    /// Air date (ISO).
    pub air_date: Option<String>,
    /// Still / screenshot URL.
    pub still_url: Option<String>,
    /// Runtime in minutes.
    pub runtime: Option<i64>,
    /// Vote average (TMDb).
    pub vote_average: Option<f64>,
    /// Vote count (TMDb).
    pub vote_count: Option<i64>,
    /// Provider's episode id (TVDb episode id / TMDb episode id).
    pub provider_id: Option<String>,
    /// Cross-provider ids for the episode when the provider returns them.
    pub remote_ids: Vec<ProviderRemoteId>,
    /// Absolute season-agnostic episode number (TVDb `absoluteNumber`); 0/None when absent.
    pub absolute_number: Option<i64>,
    /// Broadcast year (TVDb `year`).
    pub year: Option<i64>,
    /// Finale marker (TVDb `finaleType`): "season" | "midseason" | "series" | None.
    pub finale_type: Option<String>,
    /// Provider's raw episode-type label (TMDb `episode_type`: "standard" |
    /// "finale" | "season_finale" | "series_premiere" | …). Kept distinct
    /// from [`Self::finale_type`] (TVDb's marker) so provider values aren't
    /// conflated.
    pub episode_type: Option<String>,
    /// Whether this row is a standalone movie-like entry (TVDb `isMovie`);
    /// TMDb `episode_type` ("standard" | "finale" | …).
    pub is_movie: Option<bool>,
    /// Production code (TMDb `production_code`).
    pub production_code: Option<String>,
    /// Image type discriminant (TVDb `imageType`).
    pub image_type: Option<i64>,
}

/// A country / region-scoped content rating (TVDb `contentRatings`, TMDb `content_ratings.results`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderContentRating {
    /// The rating string (e.g. "TV-MA", "16").
    pub rating: String,
    /// Country code (e.g. "usa", "US").
    pub country: Option<String>,
}

/// A production company / network / studio.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderCompany {
    /// Company name.
    pub name: String,
    /// Provider's company id, if present.
    pub provider_id: Option<String>,
    /// Slug, if present.
    pub slug: Option<String>,
}

/// A trailer or video link (TMDb `videos.results[]`, TVDb `trailers[]`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProviderTrailer {
    /// Display name (TMDb `name`).
    pub name: Option<String>,
    /// URL for the trailer (resolved from TMDb `key`+`site`, or TVDb `url`).
    pub url: Option<String>,
    /// Language tag / code, if known.
    pub language: Option<String>,
    /// Runtime in minutes, if reported.
    pub runtime: Option<i64>,
    /// Video kind: "Trailer" | "Clip" | "Behind the Scenes" | ….
    pub kind: Option<String>,
    /// Whether the provider flagged it as official.
    pub is_official: Option<bool>,
    /// Provider's video id.
    pub provider_id: Option<String>,
    /// The hosting site (e.g. "YouTube", "Vimeo") — persisted for display
    /// (the resolved `url` is the watchable link).
    pub site: Option<String>,
    /// Publication timestamp (epoch seconds, UTC) when the provider reports it
    /// (TMDb `videos.results[].published_at`).
    pub published_at: Option<i64>,
}

/// An artwork / image variant (poster, backdrop, banner, still).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderImage {
    /// Absolute image URL.
    pub url: String,
    /// Image kind ("poster" | "backdrop" | "banner" | …).
    pub image_type: Option<String>,
    /// Width in pixels, if the provider reports it.
    pub width: Option<i64>,
    /// Height in pixels, if the provider reports it.
    pub height: Option<i64>,
    /// Language of the artwork, if scoped.
    pub language: Option<String>,
    /// Provider artwork score (TVDb `score`) — used to pick the best variant
    /// of a kind when more than one provider returned one.
    pub score: Option<f64>,
}

impl ProviderImage {
    /// A poster/backdrop image from a provider-returned URL. Dimensions and
    /// language are filled in only when the provider reports them.
    pub fn new(url: impl Into<String>, image_type: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            image_type: Some(image_type.into()),
            width: None,
            height: None,
            language: None,
            score: None,
        }
    }
}

/// A tag / tag-option (TVDb `tags[]`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderTag {
    /// The tag option name.
    pub name: Option<String>,
    /// The parent tag name.
    pub tag_name: Option<String>,
    /// Human help text, if any.
    pub help_text: Option<String>,
}

/// A season-type enum (TVDb `seasonTypes[]`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderSeasonType {
    /// The season type name ("Aired Order", "DVD Order", …).
    pub name: Option<String>,
    /// The machine type code.
    pub r#type: Option<String>,
    /// An alternate human name, if any.
    pub alternate_name: Option<String>,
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
// Artwork result (placeholder for future ArtworkFetcher)
// ---------------------------------------------------------------------------

/// Result type for the [`ArtworkFetcher`] trait.
///
/// This is a placeholder — the concrete shape will evolve once artwork
/// fetching is implemented.
#[derive(Debug, Clone, PartialEq)]
pub struct ArtworkResult {
    /// URL of the fetched artwork image.
    pub url: String,
    /// Type of image (e.g. "poster", "backdrop", "logo").
    pub image_type: String,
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

    // ---- new enrichment types ----

    #[test]
    fn provider_genre_equality() {
        let a = ProviderGenre {
            provider_id: Some("28".into()),
            name: "Action".into(),
            remote_ids: vec![],
        };
        let b = ProviderGenre {
            provider_id: Some("28".into()),
            name: "Action".into(),
            remote_ids: vec![],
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
            remote_ids: vec![],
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
            remote_ids: vec![],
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
            poster_url: None,
            overview: None,
            ..Default::default()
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
            ..Default::default()
        };
        assert!(meta.genres.is_empty());
        assert!(meta.cast.is_empty());
        assert!(meta.crew.is_empty());
        assert!(meta.seasons.is_empty());
        assert!(meta.artist_credits.is_empty());
    }

    #[test]
    fn provider_id_default_kind_match_for_tmdb() {
        assert_eq!(ProviderId::Tmdb.default_kind(), ProviderKind::Match);
    }

    #[test]
    fn provider_id_default_kind_enricher_for_wikipedia() {
        assert_eq!(
            ProviderId::Wikipedia.default_kind(),
            ProviderKind::FieldEnricher
        );
    }

    #[test]
    fn provider_id_serde_roundtrip() {
        let cases = &[
            (ProviderId::Tmdb, "tmdb"),
            (ProviderId::Tvdb, "tvdb"),
            (ProviderId::MusicBrainz, "musicbrainz"),
            (ProviderId::Itunes, "itunes"),
            (ProviderId::Wikipedia, "wikipedia"),
        ];
        for (id, expected_str) in cases {
            let json = serde_json::to_string(id).unwrap();
            assert_eq!(json, format!("\"{expected_str}\""));
            let parsed: ProviderId = serde_json::from_str(&json).unwrap();
            assert_eq!(&parsed, id);
        }
    }

    #[test]
    fn provider_kind_serde_roundtrip() {
        let cases = &[
            (ProviderKind::Match, "match"),
            (ProviderKind::FieldEnricher, "field_enricher"),
            (ProviderKind::ArtworkFetcher, "artwork_fetcher"),
        ];
        for (kind, expected_str) in cases {
            let json = serde_json::to_string(kind).unwrap();
            assert_eq!(json, format!("\"{expected_str}\""));
            let parsed: ProviderKind = serde_json::from_str(&json).unwrap();
            assert_eq!(&parsed, kind);
        }
    }
}
