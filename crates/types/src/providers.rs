//! Shared types for metadata provider operations.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// Identifies which external provider a metadata record came from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    Tmdb,
    Tvdb,
    Tvmaze,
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
    /// The default [`ProviderKind`] for this provider; Wikipedia's primary role
    /// is enrichment rather than matching.
    pub fn default_kind(&self) -> ProviderKind {
        match self {
            Self::Wikipedia => ProviderKind::FieldEnricher,
            _ => ProviderKind::Match,
        }
    }
}

/// A single candidate returned from a search query.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderSearchResult {
    /// Provider-specific identifier for use with [`MatchProvider::fetch_details`].
    pub provider_id: String,
    pub title: String,
    pub year: Option<i64>,
    pub media_type: ProviderMediaType,
    /// Small artwork thumbnail for the manual-resolve pick list. Providers that
    /// cannot supply one leave it `None`; the UI falls back to its placeholder.
    pub poster_url: Option<String>,
}

/// The media type classification for a provider result.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ProviderMediaType {
    #[default]
    Movie,
    Tv,
    Music,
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

/// `FromStr` never returns this today — unmatched strings fall through to
/// `Other` — but a future stricter parser may.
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

/// One localized metadata field value (display-only). `field` is a canonical
/// column key: `title`, `name`, `overview`, or `tagline`. `language` is a
/// normalized ISO 639-1 base code (en/ar/de/es/fr/pt).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderTranslation {
    pub language: String,
    pub field: String,
    pub value: String,
}

/// One alternate/translated/romanized title returned by a provider. `language`
/// is a normalized supported code when the provider reports one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderAlternateTitle {
    pub language: Option<String>,
    pub title: String,
}

/// Full metadata for a specific media item, independent of which provider produced it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProviderMetadata {
    pub provider_id: String,
    pub title: String,
    pub year: Option<i64>,
    pub media_type: ProviderMediaType,
    pub runtime: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub provider: String,
    pub release_date: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    /// Content rating (e.g. "PG-13", "TV-MA") — free text, stored verbatim.
    /// No cross-provider/region normalization; filtering is a separate concern.
    pub content_rating: Option<String>,

    pub genres: Vec<ProviderGenre>,
    pub cast: Vec<ProviderCastMember>,
    pub crew: Vec<ProviderCrewMember>,
    pub seasons: Vec<ProviderSeason>,
    pub artist_credits: Vec<ProviderArtistCredit>,

    /// Cross-provider ids — the key to the multiprovider `provider_ids` registry.
    pub remote_ids: Vec<ProviderRemoteId>,
    pub companies: Vec<ProviderCompany>,
    pub content_ratings: Vec<ProviderContentRating>,
    pub networks: Vec<ProviderCompany>,
    /// Show/movie status as the provider spells it ("Ended", "Returning Series").
    pub status: Option<String>,
    /// Original language (a BCP 47-ish code, e.g. "en").
    pub original_language: Option<String>,
    pub original_country: Option<String>,
    /// Movie franchise membership, scoped to the matching provider.
    pub franchise_id: Option<String>,
    /// First air / release date (ISO); the TV alias of `release_date`.
    pub first_aired: Option<String>,
    pub last_aired: Option<String>,
    pub next_aired: Option<String>,
    /// Average runtime in minutes (TVDb `averageRuntime` / TMDb `episode_run_time[0]`).
    pub average_runtime: Option<i64>,
    pub slug: Option<String>,
    /// Provider popularity/score signal (TVDb `score` / TMDb `popularity`).
    pub score: Option<f64>,
    pub tagline: Option<String>,
    pub budget: Option<i64>,
    pub revenue: Option<i64>,
    pub trailers: Vec<ProviderTrailer>,
    pub images: Vec<ProviderImage>,
    /// Localized display fields harvested from the provider (all supported
    /// languages).
    pub translations: Vec<ProviderTranslation>,
    /// Alternate/translated titles for matching and local search.
    pub alternate_titles: Vec<ProviderAlternateTitle>,
    /// Language of `title` (the requested provider language), normalized ISO
    /// 639-1 when known. Keeps primary-title alias rows correctly tagged.
    pub title_language: Option<String>,
    /// The provider's original-language title when exposed separately (kept
    /// even for languages outside the six supported display languages).
    pub original_title: Option<String>,
    /// True when the match is accepted but still needs human review (e.g. an
    /// exact title match with a ±1–2 year discrepancy).
    pub needs_review: bool,
}

/// A genre tag returned by a provider (e.g. "Action", "Science Fiction").
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderGenre {
    /// Provider's internal genre ID (e.g. TMDb genre ID 28 = "Action").
    pub provider_id: Option<String>,
    pub name: String,
    /// Cross-provider ids for this genre, usually empty because TMDb and TVDb
    /// use different genre numberings.
    pub remote_ids: Vec<ProviderRemoteId>,
    /// Canonical key resolved by a provider that owns a stable native genre-id
    /// map (e.g. TMDb). Other providers leave it `None` and resolve by name.
    pub canonical_key: Option<String>,
}

/// A cast member credit returned by a provider.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderCastMember {
    pub provider_id: Option<String>,
    pub name: String,
    /// Character name played (None for self/non-character roles).
    pub character: Option<String>,
    /// Order in credits (0 = top billing). None if not reported.
    pub order: Option<i64>,
    pub image_url: Option<String>,
    /// Cross-provider ids for this person (the IMDb bridge), used to reconcile
    /// the same human across providers.
    pub remote_ids: Vec<ProviderRemoteId>,
    /// Display-only localized person-name translations.
    pub translations: Vec<ProviderTranslation>,
}

/// A crew member credit returned by a provider.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderCrewMember {
    pub provider_id: Option<String>,
    pub name: String,
    pub job: String,
    pub image_url: Option<String>,
    /// Cross-provider ids for this person; see [`ProviderCastMember::remote_ids`].
    pub remote_ids: Vec<ProviderRemoteId>,
    /// Display-only localized person-name translations.
    pub translations: Vec<ProviderTranslation>,
}

/// A TV season returned by a provider's series details.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProviderSeason {
    /// Provider identities with no episode coordinate. Evidence for Apply's
    /// local-special guard only; never included in the numbered slot map.
    pub unnumbered_special_ids: Vec<String>,
    /// Season number (1-based).
    pub season_number: i64,
    pub episode_count: Option<i64>,
    pub provider_id: Option<String>,
    pub name: Option<String>,
    pub poster_url: Option<String>,
    pub overview: Option<String>,
    pub air_date: Option<String>,
    pub year: Option<i64>,
    pub episodes: Vec<ProviderEpisode>,
    pub remote_ids: Vec<ProviderRemoteId>,
    /// Season-level trailers/videos: seasons are first-class and get the same
    /// capture as shows and episodes.
    pub trailers: Vec<ProviderTrailer>,
    /// Localized season name/overview values.
    pub translations: Vec<ProviderTranslation>,
}

/// A remote / cross-provider id (TVDb `remoteIds`, TMDb `external_ids`). The same
/// id seen from multiple providers proves the entities are one and the same,
/// which is what the `provider_ids` registry is built on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProviderRemoteId {
    /// The id source ("imdb", "eidr", "tvdb", "tmdb"); TVDb calls it
    /// `sourceName`.
    pub source: String,
    /// The remote id string, e.g. "tt0903747" or "1399".
    pub id: String,
}

/// A single TV episode within a season.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProviderEpisode {
    pub season_number: i64,
    pub episode_number: i64,
    pub name: Option<String>,
    pub overview: Option<String>,
    pub air_date: Option<String>,
    pub still_url: Option<String>,
    pub runtime: Option<i64>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    pub provider_id: Option<String>,
    pub remote_ids: Vec<ProviderRemoteId>,
    /// Absolute season-agnostic episode number (TVDb `absoluteNumber`).
    pub absolute_number: Option<i64>,
    pub year: Option<i64>,
    /// Finale marker (TVDb `finaleType`): "season" | "midseason" | "series".
    pub finale_type: Option<String>,
    /// Provider's raw episode-type label (TMDb `episode_type`), kept distinct from
    /// [`Self::finale_type`] so the two vocabularies aren't conflated.
    pub episode_type: Option<String>,
    /// Whether this row is a standalone movie-like entry (TVDb `isMovie`).
    pub is_movie: Option<bool>,
    pub production_code: Option<String>,
    pub image_type: Option<i64>,
    /// Localized episode title/overview values.
    pub translations: Vec<ProviderTranslation>,
}

/// A country / region-scoped content rating (TVDb `contentRatings`, TMDb `content_ratings.results`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderContentRating {
    pub rating: String,
    pub country: Option<String>,
}

/// A production company / network / studio.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderCompany {
    pub name: String,
    pub provider_id: Option<String>,
    pub slug: Option<String>,
}

/// A trailer or video link (TMDb `videos.results[]`, TVDb `trailers[]`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProviderTrailer {
    pub name: Option<String>,
    /// URL for the trailer (resolved from TMDb `key`+`site`, or TVDb `url`).
    pub url: Option<String>,
    pub language: Option<String>,
    pub runtime: Option<i64>,
    pub kind: Option<String>,
    pub is_official: Option<bool>,
    pub provider_id: Option<String>,
    /// The hosting site ("YouTube", "Vimeo"); the resolved `url` is the
    /// watchable link.
    pub site: Option<String>,
    /// Publication timestamp in epoch seconds, when reported (TMDb
    /// `videos.results[].published_at`).
    pub published_at: Option<i64>,
}

/// An artwork / image variant (poster, backdrop, banner, still).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderImage {
    pub url: String,
    pub image_type: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub language: Option<String>,
    /// Provider artwork score (TVDb `score`), used to pick the best variant when
    /// several providers return one.
    pub score: Option<f64>,
}

impl ProviderImage {
    /// Build an image from a provider URL; dimensions and language stay unset
    /// until the provider reports them.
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
    pub name: Option<String>,
    pub tag_name: Option<String>,
    pub help_text: Option<String>,
}

/// A season-type enum (TVDb `seasonTypes[]`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderSeasonType {
    pub name: Option<String>,
    pub r#type: Option<String>,
    pub alternate_name: Option<String>,
}

/// A music artist credit from a provider (e.g. MusicBrainz artist-credits).
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderArtistCredit {
    pub provider_id: Option<String>,
    pub name: String,
    pub sort_name: Option<String>,
}

/// Placeholder result type for the `ArtworkFetcher` trait; its shape will
/// evolve once artwork fetching exists.
#[derive(Debug, Clone, PartialEq)]
pub struct ArtworkResult {
    pub url: String,
    pub image_type: String,
}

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

    #[test]
    fn provider_genre_equality() {
        let a = ProviderGenre {
            provider_id: Some("28".into()),
            name: "Action".into(),
            remote_ids: vec![],
            canonical_key: None,
        };
        let b = ProviderGenre {
            provider_id: Some("28".into()),
            name: "Action".into(),
            remote_ids: vec![],
            canonical_key: None,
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

            translations: vec![],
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

            translations: vec![],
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
            (ProviderId::Tvmaze, "tvmaze"),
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
