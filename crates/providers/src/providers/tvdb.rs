//! TVDb v4 metadata provider ([`MatchProvider`]).
//!
//! Unlike TMDb's static bearer token, TVDb needs a login step: `POST /login`
//! with `{"apikey": ...}` returns `{"data": {"token": "<jwt>"}}`, a bearer
//! token valid about a month. A 401 on any later request triggers one re-login
//! and retry, transparent to the caller.
//!
//! Content ratings only appear on the **extended** movie/series records, so
//! details fetches use `/movies/{id}/extended` and `/series/{id}/extended`.
//! Endpoints used: `/search`, `/series/{id}/extended` (`meta=episodes`,
//! `meta=translations`), `/series/{id}/episodes/default/{lang}`,
//! `/seasons/{id}/extended`, `/seasons/{id}/translations/{lang}`,
//! `/episodes/{id}/extended`, `/episodes/{id}/translations/{lang}`,
//! `/movies/{id}/extended`, `/movies/{id}/translations/{lang}`,
//! `/people/{id}/extended`, `/people/{id}/translations/{lang}`,
//! `/series|movies/{id}/artworks`, `/artwork/types`.
//! Source: <https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml>

use async_trait::async_trait;
use futures_util::stream::{self, StreamExt};
use reqwest::StatusCode;
use serde::Deserialize;
use std::sync::Mutex;

use crate::error::ProviderError;
use crate::http_client::{HttpClient, build_http_client};
use crate::traits::{MatchProvider, RateLimit};
use crate::types::{
    ProviderAlternateTitle, ProviderCastMember, ProviderCompany, ProviderContentRating,
    ProviderEpisode, ProviderGenre, ProviderImage, ProviderMediaType, ProviderMetadata,
    ProviderRemoteId, ProviderSearchResult, ProviderSeason, ProviderTrailer, ProviderTranslation,
};
use mariner_types::LibraryType;

const TVDB_API_BASE: &str = "https://api4.thetvdb.com/v4";

/// Artwork CDN: v4 `image` values are paths relative to this host (e.g.
/// `/banners/...`); see [`TvdbProvider::absolutize_image_url`].
const TVDB_ARTWORK_BASE: &str = "https://artworks.thetvdb.com";

/// Prefix that scopes movie ids, e.g. `tvdb-movie-12345`.
const PROVIDER_ID_MOVIE_PREFIX: &str = "tvdb-movie-";

/// Prefix that scopes TV ids, e.g. `tvdb-tv-67890`.
const PROVIDER_ID_TV_PREFIX: &str = "tvdb-tv-";

/// Response body from `POST /login`.
#[derive(Debug, Deserialize)]
struct TvdbLoginResponse {
    data: TvdbLoginData,
}

#[derive(Debug, Deserialize)]
struct TvdbLoginData {
    token: String,
}

/// Nearly every TVDb v4 endpoint returns a `{"data":..., "status": "..."}`
/// envelope.
#[derive(Debug, Deserialize)]
struct TvdbApiResponse<T> {
    data: Option<T>,
    links: Option<TvdbLinks>,
    #[allow(dead_code)]
    status: Option<String>,
}

// https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml#L4287-L4301
#[derive(Debug, Deserialize, Default)]
struct TvdbLinks {
    next: Option<String>,
    total_items: Option<usize>,
}

/// Deserialize an explicitly-`null` JSON value as `T::default`. `#[serde(default)]`
/// only covers a MISSING field, yet TVDb sends `"contentRatings": null` on some
/// records, which otherwise aborts the whole detail fetch.
fn deserialize_null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + serde::Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Deserialize)]
struct TvdbSearchResult {
    #[serde(default)]
    tvdb_id: Option<String>,
    /// Numeric id fallback for response shapes that omit `tvdb_id`.
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "type")]
    #[allow(dead_code)]
    entity_type: Option<String>,
    #[serde(default)]
    year: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    image_url: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    overview: Option<String>,
}

/// A content rating entry from the extended movie/series records. TVDb returns
/// one per country, but the country-code format is not verified, so the first
/// non-empty `name` is stored verbatim with no region preference.
#[derive(Debug, Deserialize)]
struct TvdbContentRating {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    country: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvdbGenre {
    id: i64,
    name: String,
    #[serde(default)]
    #[allow(dead_code)]
    slug: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvdbCharacter {
    #[serde(rename = "peopleId", default)]
    people_id: Option<i64>,
    #[serde(rename = "personName", default)]
    person_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    sort: Option<i64>,
    #[serde(default)]
    image: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvdbSeason {
    id: i64,
    #[serde(rename = "type")]
    order: Option<TvdbSeasonOrder>,
    #[serde(default)]
    name: Option<String>,
    number: i64,
    #[serde(default)]
    image: Option<String>,
}

// SeasonBaseRecord.type.id and SeriesExtendedRecord.defaultSeasonType:
// https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml
#[derive(Debug, Deserialize)]
struct TvdbSeasonOrder {
    id: Option<i64>,
}

/// Extended season detail from `GET /seasons/{id}/extended`. Season trailers are
/// NOT on the series-extended `seasons[]` array (those are base records).
#[derive(Debug, Deserialize)]
struct TvdbSeasonExtendedDetail {
    id: Option<i64>,
    // https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml#L3727-L3744
    episodes: Option<Vec<TvdbEpisode>>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    trailers: Vec<TvdbTrailer>,
    #[serde(default)]
    translations: Option<TvdbTranslations>,
    #[serde(
        rename = "nameTranslations",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    name_translations: Vec<String>,
    #[serde(
        rename = "overviewTranslations",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    overview_translations: Vec<String>,
}

/// Extended person detail from `GET /people/{id}/extended`. The
/// series/movie-extended `characters[]` array only carries `peopleId`; the IMDb
/// bridge lives here in `remoteIds[]` (`sourceName: "IMDB"`), alongside the
/// available localized-name codes.
#[derive(Debug, Deserialize)]
struct TvdbPeopleExtendedDetail {
    #[serde(
        rename = "remoteIds",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    remote_ids: Vec<TvdbRemoteId>,
    #[serde(
        rename = "nameTranslations",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    name_translations: Vec<String>,
}

#[derive(Clone, Default)]
struct TvdbPersonHarvest {
    remote_ids: Vec<ProviderRemoteId>,
    translations: Vec<ProviderTranslation>,
}

/// Bulk localized episode list from `GET /series/{id}/episodes/default/{lang}`
/// (Swagger: `getSeriesEpisodes` base record shape includes `episodes[]`).
/// Each language may require multiple pages.
#[derive(Debug, Deserialize)]
struct TvdbLocalizedEpisodes {
    episodes: Vec<TvdbLocalizedEpisode>,
}

#[derive(Debug, Deserialize)]
struct TvdbLocalizedEpisode {
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
}

/// TVDb extended-record translations block (`meta=translations`). Swagger
/// schema: TranslationExtended { nameTranslations[], overviewTranslations[],
/// alias[] }; each Translation carries language, name, overview, aliases.
#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct TvdbTranslations {
    #[serde(default)]
    name_translations: Vec<TvdbTranslation>,
    #[serde(default)]
    overview_translations: Vec<TvdbTranslation>,
}

#[derive(Debug, Deserialize, Default)]
struct TvdbTranslation {
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    tagline: Option<String>,
    #[serde(default)]
    aliases: Vec<String>,
}

fn tvdb_translations(
    translations: Option<&TvdbTranslations>,
    title_field: &str,
) -> Vec<ProviderTranslation> {
    let Some(translations) = translations else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for tr in &translations.name_translations {
        let Some(language) = tr
            .language
            .as_deref()
            .and_then(mariner_types::normalize_language)
            .filter(|l| mariner_types::is_supported_metadata_language(l))
        else {
            continue;
        };
        if let Some(name) = tr.name.as_deref().filter(|v| !v.trim().is_empty()) {
            out.push(ProviderTranslation {
                language: language.clone(),
                field: title_field.to_owned(),
                value: name.to_owned(),
            });
        }
        if let Some(tagline) = tr.tagline.as_deref().filter(|v| !v.trim().is_empty()) {
            out.push(ProviderTranslation {
                language: language.clone(),
                field: "tagline".to_owned(),
                value: tagline.to_owned(),
            });
        }
    }
    for tr in &translations.overview_translations {
        let Some(language) = tr
            .language
            .as_deref()
            .and_then(mariner_types::normalize_language)
            .filter(|l| mariner_types::is_supported_metadata_language(l))
        else {
            continue;
        };
        if let Some(overview) = tr.overview.as_deref().filter(|v| !v.trim().is_empty()) {
            out.push(ProviderTranslation {
                language,
                field: "overview".to_owned(),
                value: overview.to_owned(),
            });
        }
    }
    out
}

fn tvdb_alternate_titles(translations: Option<&TvdbTranslations>) -> Vec<ProviderAlternateTitle> {
    let Some(translations) = translations else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for tr in &translations.name_translations {
        let language = tr
            .language
            .as_deref()
            .and_then(mariner_types::normalize_language)
            .filter(|l| mariner_types::is_supported_metadata_language(l));
        if let Some(language) = &language
            && let Some(name) = tr.name.as_deref().filter(|v| !v.trim().is_empty())
        {
            out.push(ProviderAlternateTitle {
                language: Some(language.clone()),
                title: name.to_owned(),
            });
        }
        let Some(language) = language else { continue };
        for alias in &tr.aliases {
            if !alias.trim().is_empty() {
                out.push(ProviderAlternateTitle {
                    language: Some(language.clone()),
                    title: alias.trim().to_owned(),
                });
            }
        }
    }
    out
}

/// TVDb's extended record `name` is the original-language title; tag it with
/// `originalLanguage` (falling back to a translation entry matching the base
/// name, then none) instead of assuming English.
fn tvdb_title_language(
    base_name: Option<&str>,
    translations: Option<&TvdbTranslations>,
    original_language: Option<&str>,
) -> Option<String> {
    if let Some(language) = original_language.and_then(mariner_types::normalize_language) {
        return Some(language);
    }
    let name = base_name.map(str::trim)?;
    translations?
        .name_translations
        .iter()
        .find(|tr| tr.name.as_deref().map(str::trim) == Some(name))
        .and_then(|tr| tr.language.as_deref())
        .and_then(mariner_types::normalize_language)
}

fn tvdb_original_title(
    translations: Option<&TvdbTranslations>,
    original_language: Option<&str>,
) -> Option<String> {
    let original = original_language.and_then(mariner_types::normalize_language)?;
    translations?
        .name_translations
        .iter()
        .find(|tr| {
            tr.language
                .as_deref()
                .and_then(mariner_types::normalize_language)
                .as_deref()
                == Some(original.as_str())
        })
        .and_then(|tr| tr.name.clone())
        .filter(|name| !name.trim().is_empty())
}

fn tvdb_language_code(base: &str) -> Option<&'static str> {
    match base {
        "en" => Some("eng"),
        "ar" => Some("ara"),
        "de" => Some("deu"),
        "es" => Some("spa"),
        "fr" => Some("fra"),
        "pt" => Some("por"),
        _ => None,
    }
}

/// TVDb availability arrays (for example a season's `nameTranslations`) can
/// return a single comma-separated string (`["spa,fra,eng"]`) instead of one
/// code per element. Split both shapes and keep only supported languages,
/// preferring the first code seen for each language.
fn supported_tvdb_translation_codes(
    codes: impl IntoIterator<Item = String>,
    include_english: bool,
) -> Vec<(String, &'static str)> {
    let mut out: Vec<(String, &'static str)> = Vec::new();
    for code in codes {
        for code in code.split(',') {
            let code = code.trim();
            let Some(language) = supported_language_from_tvdb_code(code) else {
                continue;
            };
            if !include_english && language == "en" {
                continue;
            }
            if out.iter().any(|(_, existing)| *existing == language) {
                continue;
            }
            out.push((code.to_owned(), language));
        }
    }
    out
}

fn supported_language_from_tvdb_code(code: &str) -> Option<&'static str> {
    match code.to_ascii_lowercase().as_str() {
        "eng" => Some("en"),
        "ara" => Some("ar"),
        "deu" | "ger" => Some("de"),
        "spa" => Some("es"),
        "fra" | "fre" => Some("fr"),
        "por" => Some("pt"),
        _ => None,
    }
}

/// Movie detail from `GET /movies/{id}/extended` (extended record).
#[derive(Debug, Deserialize)]
struct TvdbMovieExtendedDetail {
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "originalLanguage", default)]
    original_language: Option<String>,
    #[serde(default)]
    year: Option<String>,
    #[serde(default)]
    runtime: Option<i32>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    #[allow(dead_code)] // documents the API shape; never surfaced (Issue 13)
    score: Option<f64>,
    #[serde(
        rename = "contentRatings",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    content_ratings: Vec<TvdbContentRating>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    genres: Vec<TvdbGenre>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    characters: Vec<TvdbCharacter>,
    #[serde(default)]
    translations: Option<TvdbTranslations>,
}

/// Series detail from `GET /series/{id}/extended`; `episodes[]` is only
/// populated when the request includes `?meta=episodes`.
#[derive(Debug, Deserialize)]
struct TvdbSeriesExtendedDetail {
    id: Option<i64>,
    #[serde(rename = "defaultSeasonType")]
    default_season_type: Option<i64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    year: Option<String>,
    #[serde(rename = "firstAired", default)]
    first_aired: Option<String>,
    #[serde(rename = "averageRuntime", default)]
    average_runtime: Option<i32>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    score: Option<f64>,
    #[serde(
        rename = "contentRatings",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    content_ratings: Vec<TvdbContentRating>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    genres: Vec<TvdbGenre>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    characters: Vec<TvdbCharacter>,
    seasons: Option<Vec<TvdbSeason>>,
    episodes: Option<Vec<TvdbEpisode>>,
    #[serde(
        rename = "remoteIds",
        default,
        deserialize_with = "deserialize_null_as_default"
    )]
    remote_ids: Vec<TvdbRemoteId>,
    #[serde(default)]
    slug: Option<String>,
    #[serde(rename = "lastAired", default)]
    last_aired: Option<String>,
    #[serde(rename = "nextAired", default)]
    next_aired: Option<String>,
    #[serde(rename = "originalCountry", default)]
    original_country: Option<String>,
    #[serde(rename = "originalLanguage", default)]
    original_language: Option<String>,
    #[serde(rename = "originalNetwork", default)]
    original_network: Option<TvdbCompany>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    companies: Vec<TvdbCompany>,
    #[serde(default)]
    status: Option<TvdbStatus>,
    #[serde(default, deserialize_with = "deserialize_null_as_default")]
    trailers: Vec<TvdbTrailer>,
    #[serde(default)]
    translations: Option<TvdbTranslations>,
}

/// An episode from `GET /series/{id}/extended?meta=episodes`.
#[derive(Debug, Deserialize)]
struct TvdbEpisode {
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    aired: Option<String>,
    #[serde(default)]
    runtime: Option<i32>,
    #[serde(default)]
    image: Option<String>,
    #[serde(rename = "imageType", default)]
    image_type: Option<i64>,
    #[serde(rename = "isMovie", default)]
    is_movie: Option<i64>,
    #[serde(rename = "seasonNumber", default)]
    season_number: Option<i64>,
    /// Position within the season.
    #[serde(default)]
    number: Option<i64>,
    #[serde(rename = "absoluteNumber", default)]
    absolute_number: Option<i64>,
    #[serde(rename = "finaleType", default)]
    finale_type: Option<String>,
    #[serde(default)]
    translations: Option<TvdbTranslations>,
}

/// A remote / cross-provider id from `remoteIds` (sourceName + id).
#[derive(Debug, Deserialize)]
struct TvdbRemoteId {
    #[serde(rename = "sourceName", default)]
    source_name: Option<String>,
    id: String,
}

#[derive(Debug, Deserialize)]
struct TvdbCompany {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    slug: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvdbStatus {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvdbTrailer {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    runtime: Option<i64>,
}

/// An artwork record from `GET /series/{id}/artworks` / `movies/{id}/artworks`.
/// The kind is either embedded (`type: { id, name }`) or a bare `imageType` id
/// resolved through `GET /artwork/types`.
#[derive(Debug, Deserialize)]
struct TvdbArtwork {
    #[serde(default)]
    image: Option<String>,
    #[serde(rename = "imageType", default)]
    image_type_id: Option<i64>,
    #[serde(rename = "type", default)]
    art_type: Option<TvdbArtworkType>,
    #[serde(default)]
    score: Option<f64>,
    #[serde(default)]
    width: Option<i64>,
    #[serde(default)]
    height: Option<i64>,
    #[serde(default)]
    language: Option<String>,
}

/// An artwork type, either embedded on an artwork record or from
/// `GET /artwork/types` (`ArtworkType: { id, name, slug }`).
#[derive(Debug, Deserialize)]
struct TvdbArtworkType {
    #[serde(default)]
    #[allow(dead_code)] // documents the API shape; resolution uses `name`
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
}

/// An entry from `GET /artwork/types` — the id → name map for `imageType`.
#[derive(Debug, Deserialize)]
struct TvdbArtworkTypeEntry {
    id: i64,
    name: String,
}

/// A metadata provider that queries the TVDb v4 API.
///
/// Login is **lazy**: nothing is requested at construction. The first
/// [`search`](crate::traits::MatchProvider::search) or
/// [`fetch_details`](crate::traits::MatchProvider::fetch_details)
/// performs `POST /login` to exchange the API key for a bearer token, and a 401
/// later re-logins and retries once, transparently.
///
/// # Example
///
/// ```rust,ignore
/// use mariner_providers::TvdbProvider;
/// use mariner_providers::MetadataProvider;
///
/// let provider = TvdbProvider::new("your-api-key".to_string())?;
/// let results = provider.search("Example Title", &LibraryType::Movie).await?;
/// ```
pub struct TvdbProvider {
    client: HttpClient,
    /// Kept for re-login when the token expires.
    api_key: String,
    /// `Mutex` for interior mutability, so token refresh works through
    /// `&self` methods.
    token: Mutex<Option<String>>,
    /// Per-process person harvest cache (remote ids + localized names): the
    /// IMDb bridge and translations use dedicated `GET /people/{id}/extended`
    /// calls per distinct cast member, and a franchise's shared cast would
    /// otherwise be re-fetched for every item. Successes only, so a failed
    /// fetch is retried next time.
    person_ids_cache: std::sync::Mutex<std::collections::HashMap<i64, TvdbPersonHarvest>>,
    /// Per-process artwork-type-id → name map from `GET /artwork/types`, fetched
    /// once rather than per item. Successes only; records whose type is embedded
    /// (`type.name`) never need it.
    artwork_types_cache: std::sync::Mutex<Option<std::collections::HashMap<i64, String>>>,
    /// Override API base URL — used in tests with a mock server.
    #[cfg(any(test, feature = "test-utils"))]
    base_url: Option<String>,
}

/// Configuration for [`TvdbProvider::with_client_token`].
pub struct ClientTokenConfig {
    /// Kept for re-login when the token expires.
    pub api_key: String,
    pub client: HttpClient,
    /// Pre-set bearer token, e.g. for tests that must not hit the real login.
    pub token: String,
}

/// Configuration for [`TvdbProvider::with_mock_base`].
#[cfg(test)]
pub struct TvdbMockBaseConfig {
    pub api_key: String,
    pub client: HttpClient,
    pub token: String,
    /// e.g. `mock_server.uri() + "/v4"`.
    pub base_url: String,
}

impl TvdbProvider {
    /// Create a provider with the given TVDb API key; login happens lazily on
    /// the first API call.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ProviderFailure`] if the HTTP client cannot
    /// be initialised (e.g. TLS backend failure).
    pub fn new(api_key: String) -> Result<Self, ProviderError> {
        let client = build_http_client()?;
        Ok(Self {
            client,
            api_key,
            token: Mutex::new(None),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            artwork_types_cache: std::sync::Mutex::new(None),
            #[cfg(any(test, feature = "test-utils"))]
            base_url: None,
        })
    }

    /// Create a provider with a custom HTTP client and a pre-set token, e.g.
    /// for tests that must not hit the real login endpoint.
    pub fn with_client_token(config: ClientTokenConfig) -> Self {
        Self {
            client: config.client,
            api_key: config.api_key,
            token: Mutex::new(Some(config.token)),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            artwork_types_cache: std::sync::Mutex::new(None),
            #[cfg(any(test, feature = "test-utils"))]
            base_url: None,
        }
    }

    /// Create a `TvdbProvider` pointed at a mock server URL — test only.
    #[cfg(test)]
    pub fn with_mock_base(config: TvdbMockBaseConfig) -> Self {
        Self {
            client: config.client,
            api_key: config.api_key,
            token: Mutex::new(Some(config.token)),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            artwork_types_cache: std::sync::Mutex::new(None),
            base_url: Some(config.base_url),
        }
    }

    #[cfg(feature = "test-utils")]
    pub fn for_test_server(base_url: String) -> Self {
        let mut provider = Self::with_client_token(ClientTokenConfig {
            api_key: "test".into(),
            client: crate::http_client::build_test_http_client(),
            token: "test".into(),
        });
        provider.base_url = Some(base_url);
        provider
    }

    /// Return the API base URL, honouring any test override.
    fn api_base(&self) -> &str {
        #[cfg(any(test, feature = "test-utils"))]
        if let Some(ref url) = self.base_url {
            return url;
        }
        TVDB_API_BASE
    }

    fn api_url(&self, path: &str) -> String {
        format!("{}/{}", self.api_base(), path)
    }

    fn current_token(&self) -> String {
        self.token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_default()
    }

    /// Pick the first non-empty content rating name. TVDb ratings are
    /// per-country records and the country-code format is not verified, so no
    /// region preference is applied — the value is stored verbatim.
    fn pick_content_rating(ratings: &[TvdbContentRating]) -> Option<String> {
        ratings
            .iter()
            .find_map(|r| r.name.clone())
            .filter(|s| !s.trim().is_empty())
    }

    /// Ensure a token has been obtained (lazy login on first use).
    async fn ensure_token(&self) -> Result<(), ProviderError> {
        let need_login = self
            .token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none();
        if need_login {
            self.refresh_token().await?;
        }
        Ok(())
    }

    /// Login (or re-login): `POST /login` with `{"apikey": ...}`, storing the
    /// returned bearer token.
    async fn refresh_token(&self) -> Result<(), ProviderError> {
        let url = self.api_url("login");

        let response = self
            .client
            .post(&url)
            .json(&serde_json::json!({ "apikey": self.api_key }))
            .send()
            .await
            .map_err(|e| {
                ProviderError::ProviderFailure(format!("TVDb login request failed: {e}"))
            })?;

        let status = response.status();

        if status == StatusCode::UNAUTHORIZED {
            return Err(ProviderError::InvalidCredentials(
                "TVDb login failed: invalid API key".to_string(),
            ));
        }

        if !status.is_success() {
            return Err(ProviderError::ProviderFailure(format!(
                "TVDb login returned HTTP {status}"
            )));
        }

        let body: TvdbLoginResponse = response.json().await.map_err(|e| {
            ProviderError::ProviderFailure(format!("failed to parse TVDb login response: {e}"))
        })?;

        *self.token.lock().unwrap_or_else(|e| e.into_inner()) = Some(body.data.token);

        Ok(())
    }

    /// Startup credential probe — forces the lazy login so a dead API key is
    /// caught at boot instead of silently starving TV enrichment. Callers
    /// disable the provider on `InvalidCredentials`; transient failures keep it.
    pub async fn validate_credentials(&self) -> Result<(), ProviderError> {
        self.ensure_token().await
    }

    /// Send a GET request, handling auth and auto-refresh on 401.
    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ProviderError> {
        self.get_page(path, query).await.map(|(data, _)| data)
    }

    async fn get_page<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<(T, TvdbLinks), ProviderError> {
        let response = self.send_get(path, query).await?;
        let status = response.status();

        // On 401, refresh the token and retry exactly once.
        if status == StatusCode::UNAUTHORIZED {
            self.refresh_token().await?;
            return self.send_get_retry(path, query).await;
        }

        Self::check_response(response, status, path).await
    }

    /// Harvest the cross-provider `remote_ids` (e.g. the IMDb id) for each
    /// distinct person id seen in a details fetch.
    ///
    /// `characters[]` carries only TVDb's own `peopleId`, so the bridge needs
    /// one `GET /people/{id}/extended` per distinct person. Those run
    /// concurrently under a small fan-out because a 30–60-person cast otherwise
    /// costs N sequential round trips and dominates per-item latency; failures
    /// are lenient, and results are cached per person so a franchise's shared
    /// cast is fetched once per process.
    async fn people_remote_ids(
        &self,
        people_ids: impl IntoIterator<Item = i64>,
    ) -> std::collections::HashMap<i64, TvdbPersonHarvest> {
        /// Cap on concurrent `people/{id}/extended` fetches per harvest call.
        const FANOUT: usize = 8;

        let mut harvest_by_person: std::collections::HashMap<i64, TvdbPersonHarvest> =
            std::collections::HashMap::new();
        let mut uncached: Vec<i64> = Vec::new();
        for id in people_ids {
            if let Some(cached) = self
                .person_ids_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .cloned()
            {
                harvest_by_person.insert(id, cached);
            } else if !uncached.contains(&id) {
                uncached.push(id);
            }
        }
        if uncached.is_empty() {
            return harvest_by_person;
        }

        let fetched: Vec<(i64, Result<TvdbPersonHarvest, ProviderError>)> =
            stream::iter(uncached.iter().copied())
                .map(|id| async move {
                    let detail = self
                        .get_json::<TvdbPeopleExtendedDetail>(&format!("people/{id}/extended"), &[])
                        .await;
                    let harvest = match detail {
                        Ok(detail) => {
                            let remote_ids = detail
                                .remote_ids
                                .into_iter()
                                .filter_map(|r| {
                                    r.source_name.map(|source_name| ProviderRemoteId {
                                        source: source_name,
                                        id: r.id,
                                    })
                                })
                                .collect::<Vec<_>>();
                            let mut translations = Vec::new();
                            for (code, language) in
                                supported_tvdb_translation_codes(detail.name_translations, false)
                            {
                                if let Ok(translation) = self
                                    .get_json::<TvdbTranslation>(
                                        &format!("people/{id}/translations/{code}"),
                                        &[],
                                    )
                                    .await
                                    && let Some(name) = translation
                                        .name
                                        .map(|n| n.trim().to_owned())
                                        .filter(|n| !n.is_empty())
                                {
                                    translations.push(ProviderTranslation {
                                        language: language.to_owned(),
                                        field: "name".to_owned(),
                                        value: name,
                                    });
                                }
                            }
                            Ok(TvdbPersonHarvest {
                                remote_ids,
                                translations,
                            })
                        }
                        Err(error) => Err(error),
                    };
                    (id, harvest)
                })
                .buffer_unordered(FANOUT)
                .collect()
                .await;

        for (id, harvest) in fetched {
            let harvest = harvest.unwrap_or_default();
            self.person_ids_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, harvest.clone());
            harvest_by_person.insert(id, harvest);
        }
        harvest_by_person
    }

    /// Gather a complete language before attaching any translations.
    // https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml#L1911-L1921
    // Page numbers start at zero. Never follow a supplied URL with our token.
    async fn translated_pages(
        &self,
        series_id: &str,
        code: &str,
        inventory_size: usize,
    ) -> Result<Vec<TvdbLocalizedEpisode>, ProviderError> {
        let path = format!("series/{series_id}/episodes/default/{code}");
        let mut rows = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut total = None;
        // Every nonterminal page must contribute at least one distinct episode.
        for page in 0..=inventory_size {
            let (response, links) = self
                .get_page::<TvdbLocalizedEpisodes>(&path, &[("page", &page.to_string())])
                .await?;
            if let Some(count) = links.total_items
                && total.replace(count).is_some_and(|old| old != count)
            {
                return Err(ProviderError::ProviderFailure(
                    "TVDb translation total changed".into(),
                ));
            }
            let more = links.next.is_some_and(|url| !url.is_empty());
            if (more && response.episodes.is_empty())
                || response.episodes.iter().any(|ep| !seen.insert(ep.id))
            {
                return Err(ProviderError::ProviderFailure(
                    "invalid TVDb translation page".into(),
                ));
            }
            rows.extend(response.episodes);
            if more && rows.len() >= inventory_size {
                return Err(ProviderError::ProviderFailure(
                    "TVDb pagination exceeds series inventory".into(),
                ));
            }
            if !more {
                if total.is_some_and(|n| n != rows.len()) {
                    return Err(ProviderError::ProviderFailure(
                        "incomplete TVDb translation pages".into(),
                    ));
                }
                return Ok(rows);
            }
        }
        Err(ProviderError::ProviderFailure(
            "too many TVDb translation pages".into(),
        ))
    }

    async fn fill_episode_translations(
        &self,
        series_id: &str,
        episodes_by_show: &mut std::collections::HashMap<i64, Vec<ProviderEpisode>>,
        replacement: bool,
    ) -> Result<(), ProviderError> {
        let inventory_size = episodes_by_show.values().map(Vec::len).sum::<usize>();
        for language in mariner_types::SUPPORTED_METADATA_LANGUAGES {
            let Some(code) = tvdb_language_code(language) else {
                continue;
            };
            let Some(response) = super::supplement(
                self.translated_pages(series_id, code, inventory_size).await,
                replacement,
            )?
            else {
                continue;
            };
            // getSeriesSeasonEpisodesTranslated does not promise one row per
            // base episode. Validate pagination against its own total and
            // identities against the base inventory, never text availability.
            let mut localized: std::collections::HashMap<i64, (Option<String>, Option<String>)> =
                response
                    .into_iter()
                    .map(|ep| (ep.id, (ep.name, ep.overview)))
                    .collect();
            for episodes in episodes_by_show.values_mut() {
                for ep in episodes.iter_mut() {
                    let Some(episode_id) = ep
                        .provider_id
                        .as_deref()
                        .and_then(|id| id.parse::<i64>().ok())
                    else {
                        continue;
                    };
                    let Some((name, overview)) = localized.remove(&episode_id) else {
                        continue;
                    };
                    let base_language = "en";
                    for (field, value, base_value) in [
                        ("title", name.as_deref(), ep.name.as_deref()),
                        ("overview", overview.as_deref(), ep.overview.as_deref()),
                    ] {
                        let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
                            continue;
                        };
                        // Never store an untranslated base fallback as a translation.
                        if *language != base_language
                            && base_value.is_some_and(|base| {
                                mariner_types::normalize_name(base)
                                    == mariner_types::normalize_name(value)
                            })
                        {
                            continue;
                        }
                        if ep
                            .translations
                            .iter()
                            .any(|t| t.language == *language && t.field == field)
                        {
                            continue;
                        }
                        ep.translations.push(ProviderTranslation {
                            language: (*language).to_owned(),
                            field: field.to_owned(),
                            value: value.to_owned(),
                        });
                    }
                }
            }
            if replacement && !localized.is_empty() {
                return Err(ProviderError::ProviderFailure(
                    "unknown TVDb localized episode".into(),
                ));
            }
        }
        Ok(())
    }

    async fn fetch_season_translations(
        &self,
        season_id: i64,
        name_codes: &[String],
        overview_codes: &[String],
        base_name: Option<&str>,
        base_overview: Option<&str>,
        replacement: bool,
    ) -> Result<Vec<ProviderTranslation>, ProviderError> {
        let mut codes = supported_tvdb_translation_codes(name_codes.to_vec(), false);
        for (code, language) in supported_tvdb_translation_codes(overview_codes.to_vec(), false) {
            if !codes.iter().any(|(_, existing)| *existing == language) {
                codes.push((code, language));
            }
        }
        let mut out = Vec::new();
        for (code, language) in codes {
            let Some(translation) = super::supplement(
                self.get_json::<TvdbTranslation>(
                    &format!("seasons/{season_id}/translations/{code}"),
                    &[],
                )
                .await,
                replacement,
            )?
            else {
                continue;
            };
            if let Some(name) = translation.name.as_deref().map(str::trim)
                && !name.is_empty()
                && base_name.map(str::trim) != Some(name)
            {
                out.push(ProviderTranslation {
                    language: language.to_owned(),
                    field: "name".to_owned(),
                    value: name.to_owned(),
                });
            }
            if let Some(overview) = translation.overview.as_deref().map(str::trim)
                && !overview.is_empty()
                && base_overview.map(str::trim) != Some(overview)
            {
                out.push(ProviderTranslation {
                    language: language.to_owned(),
                    field: "overview".to_owned(),
                    value: overview.to_owned(),
                });
            }
        }
        Ok(out)
    }

    async fn search_internal(
        &self,
        query: &str,
        media_type: &LibraryType,
        year: Option<i64>,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        self.ensure_token().await?;
        let (tvdb_type, provider_media_type, prefix) = match media_type {
            LibraryType::Movie => ("movie", ProviderMediaType::Movie, PROVIDER_ID_MOVIE_PREFIX),
            LibraryType::Tv => ("series", ProviderMediaType::Tv, PROVIDER_ID_TV_PREFIX),
            other => {
                return Err(ProviderError::ProviderFailure(format!(
                    "TVDb search does not support media type: {other:?}"
                )));
            }
        };
        let year_str = year.map(|y| y.to_string());
        let mut params: Vec<(&str, &str)> = vec![("query", query), ("type", tvdb_type)];
        if let Some(year_str) = year_str.as_deref() {
            params.push(("year", year_str));
        }
        let results: Vec<TvdbSearchResult> = self.get_json("search", &params).await?;
        let mapped: Vec<ProviderSearchResult> = results
            .into_iter()
            .map(|r| {
                let tvdb_id = r.tvdb_id.or(r.id).unwrap_or_default();
                let title = r.name.unwrap_or_default();
                let year = r.year.as_ref().and_then(|y| y.parse::<i64>().ok());
                ProviderSearchResult {
                    provider_id: format!("{prefix}{tvdb_id}"),
                    title,
                    year,
                    media_type: provider_media_type.clone(),
                    poster_url: Self::absolutize_image_url(r.image_url.clone()),
                }
            })
            .collect();
        if mapped.is_empty() {
            return Err(ProviderError::NotFound(query.to_string()));
        }
        Ok(mapped)
    }

    /// Resolve the artwork-type id → name map from `GET /artwork/types`, cached
    /// per process rather than fetched per item. A failure yields an empty map
    /// (lenient) — embedded `type.name` still resolves and the detail poster
    /// always survives. Type ids are never hardcoded, since the v4 swagger does
    /// not treat them as stable.
    async fn artwork_types(&self) -> Result<std::collections::HashMap<i64, String>, ProviderError> {
        {
            let cache = self
                .artwork_types_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(map) = cache.as_ref() {
                return Ok(map.clone());
            }
        }
        let map: std::collections::HashMap<_, _> = self
            .get_json::<Vec<TvdbArtworkTypeEntry>>("artwork/types", &[])
            .await?
            .into_iter()
            .map(|e| (e.id, e.name))
            .collect();
        *self
            .artwork_types_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(map.clone());
        Ok(map)
    }

    /// Harvest poster + backdrop artwork from the item's artworks endpoint. One
    /// lenient call: a failure yields no variants rather than failing the fetch
    /// (the detail's `image` poster always survives). Keeps the kinds Mariner
    /// displays — poster, backdrop and still — resolving the type from the
    /// embedded `type.name` or the cached `/artwork/types` map.
    async fn fetch_artworks(
        &self,
        owner_path: &str,
        replacement: bool,
    ) -> Result<Vec<ProviderImage>, ProviderError> {
        let types = super::supplement(self.artwork_types().await, replacement)?.unwrap_or_default();
        let artworks = super::supplement(
            self.get_json::<Vec<TvdbArtwork>>(&format!("{owner_path}/artworks"), &[])
                .await,
            replacement,
        )?
        .unwrap_or_default();
        Ok(artworks
            .into_iter()
            .filter_map(|art| {
                let url = Self::absolutize_image_url(art.image.filter(|u| !u.is_empty()))?;
                let kind = art
                    .art_type
                    .as_ref()
                    .and_then(|t| t.name.as_deref())
                    .or_else(|| {
                        art.image_type_id
                            .and_then(|id| types.get(&id).map(String::as_str))
                    })
                    .and_then(Self::normalize_artwork_kind)?;
                Some(ProviderImage {
                    url,
                    image_type: Some(kind.to_owned()),
                    width: art.width,
                    height: art.height,
                    language: art.language,
                    score: art.score,
                })
            })
            .collect())
    }

    /// Map a TVDb artwork type name ("Poster", "Background", "Fanart", …) onto
    /// Mariner's kind vocabulary; unknown kinds are skipped by the caller.
    fn normalize_artwork_kind(name: &str) -> Option<&'static str> {
        match name.trim().to_ascii_lowercase().as_str() {
            "poster" => Some("poster"),
            "background" | "fanart" => Some("backdrop"),
            "still" | "thumbnail" => Some("still"),
            _ => None,
        }
    }

    /// The v4 API returns artwork `image` values as paths RELATIVE to the artwork
    /// CDN (e.g. `/banners/...`), while Mariner stores absolute URLs — a relative
    /// one makes the image service's fetch fail with a reqwest "builder error".
    /// Empty/whitespace values (character records carry `"image": ""`) become
    /// no-image rather than a `""` that breaks the origin fetch.
    fn absolutize_image_url(url: Option<String>) -> Option<String> {
        url.and_then(|u| {
            if u.trim().is_empty() {
                None
            } else if u.starts_with('/') {
                Some(format!("{TVDB_ARTWORK_BASE}{u}"))
            } else {
                Some(u)
            }
        })
    }

    /// Send a GET request without token refresh (used for the retry).
    async fn send_get_retry<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<(T, TvdbLinks), ProviderError> {
        let response = self.send_get(path, query).await?;
        let status = response.status();
        Self::check_response(response, status, path).await
    }

    /// Build and send the GET request with the current auth header.
    async fn send_get(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<reqwest::Response, ProviderError> {
        let url = self.api_url(path);

        self.client
            .get(&url)
            .header("Authorization", self.auth_header())
            .query(query)
            .send()
            .await
            .map_err(|e| ProviderError::ProviderFailure(format!("HTTP request failed: {e}")))
    }

    /// Build the `Authorization` header value.
    fn auth_header(&self) -> String {
        format!("Bearer {}", self.current_token())
    }

    /// Check the response status and deserialize through the TVDb envelope.
    async fn check_response<T: for<'de> Deserialize<'de>>(
        response: reqwest::Response,
        status: StatusCode,
        path: &str,
    ) -> Result<(T, TvdbLinks), ProviderError> {
        if status == StatusCode::NOT_FOUND {
            return Err(ProviderError::NotFound(format!(
                "TVDb returned 404 for {path}"
            )));
        }

        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(ProviderError::RateLimited(
                "TVDb rate limit exceeded".to_string(),
            ));
        }

        if !status.is_success() {
            return Err(ProviderError::ProviderFailure(format!(
                "TVDb returned HTTP {status}"
            )));
        }

        // TVDb v4 wraps data in a `{"data":..., "status": "..."}` envelope.
        let envelope: TvdbApiResponse<T> = response.json().await.map_err(|e| {
            ProviderError::ProviderFailure(format!("failed to parse TVDb response: {e}"))
        })?;

        envelope
            .data
            .map(|data| (data, envelope.links.unwrap_or_default()))
            .ok_or_else(|| {
                ProviderError::ProviderFailure(
                    "TVDb response missing data field (status unknown)".to_string(),
                )
            })
    }
}

#[async_trait]
impl MatchProvider for TvdbProvider {
    fn name(&self) -> &'static str {
        "tvdb"
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        None // No published numeric rate limit per TVDb docs
    }

    async fn search(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        self.search_internal(query, media_type, None).await
    }

    async fn search_with_filters(
        &self,
        query: &str,
        media_type: &LibraryType,
        _language: &str,
        year: Option<i64>,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        match self.search_internal(query, media_type, year).await {
            // If the exact year filter returns nothing, retry unfiltered so
            // the gateway's ±2 year tolerance can accept a release-year shift.
            Err(ProviderError::NotFound(_)) if year.is_some() => {
                self.search_internal(query, media_type, None).await
            }
            other => other,
        }
    }

    async fn fetch_alternate_titles(
        &self,
        provider_id: &str,
        _library_type: &LibraryType,
        language: &str,
    ) -> Result<Vec<ProviderAlternateTitle>, ProviderError> {
        self.ensure_token().await?;
        let base = mariner_types::normalize_language(language).unwrap_or_else(|| "en".into());
        let Some(lang) = tvdb_language_code(&base) else {
            return Ok(Vec::new());
        };
        let (id, kind) = if let Some(id) = provider_id.strip_prefix(PROVIDER_ID_MOVIE_PREFIX) {
            (id, "movies")
        } else if let Some(id) = provider_id.strip_prefix(PROVIDER_ID_TV_PREFIX) {
            (id, "series")
        } else {
            return Ok(Vec::new());
        };
        let path = format!("{kind}/{id}/translations/{lang}");
        let record: TvdbTranslation = match self.get_json(&path, &[]).await {
            Ok(data) => data,
            Err(ProviderError::NotFound(_)) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut out = Vec::new();
        if let Some(name) = record.name.filter(|v| !v.trim().is_empty()) {
            out.push(ProviderAlternateTitle {
                language: Some(base.clone()),
                title: name,
            });
        }
        for alias in record.aliases {
            if !alias.trim().is_empty() {
                out.push(ProviderAlternateTitle {
                    language: Some(base.clone()),
                    title: alias.trim().to_owned(),
                });
            }
        }
        Ok(out)
    }

    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        self.details(provider_id, false).await
    }

    async fn fetch_replacement(
        &self,
        provider_id: &str,
        _language: &str,
    ) -> Result<ProviderMetadata, ProviderError> {
        self.details(provider_id, true).await
    }

    fn canonical_provider_id(&self, id: &str, library_type: &LibraryType) -> String {
        if id.starts_with(PROVIDER_ID_MOVIE_PREFIX) || id.starts_with(PROVIDER_ID_TV_PREFIX) {
            return id.to_owned();
        }
        match library_type {
            LibraryType::Movie => format!("{PROVIDER_ID_MOVIE_PREFIX}{id}"),
            LibraryType::Tv => format!("{PROVIDER_ID_TV_PREFIX}{id}"),
            _ => id.to_owned(),
        }
    }
}

impl TvdbProvider {
    async fn details(
        &self,
        provider_id: &str,
        replacement: bool,
    ) -> Result<ProviderMetadata, ProviderError> {
        self.ensure_token().await?;

        // The prefix determines both the media type and the numeric TVDb id.
        let (tvdb_id, media_type) =
            if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_MOVIE_PREFIX) {
                (id_str, ProviderMediaType::Movie)
            } else if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_TV_PREFIX) {
                (id_str, ProviderMediaType::Tv)
            } else {
                return Err(ProviderError::NotFound(provider_id.to_string()));
            };

        match media_type {
            ProviderMediaType::Movie => {
                let detail: TvdbMovieExtendedDetail = self
                    .get_json(
                        &format!("movies/{tvdb_id}/extended"),
                        &[("meta", "translations")],
                    )
                    .await
                    .map_err(|e| match e {
                        ProviderError::NotFound(_) => {
                            ProviderError::NotFound(provider_id.to_string())
                        }
                        other => other,
                    })?;

                super::verify_response_id(tvdb_id, detail.id, replacement)?;
                let year = detail.year.as_ref().and_then(|y| y.parse::<i64>().ok());

                let genres: Vec<ProviderGenre> = detail
                    .genres
                    .into_iter()
                    .map(|g| ProviderGenre {
                        provider_id: Some(g.id.to_string()),
                        name: g.name,
                        remote_ids: vec![],
                        canonical_key: None,
                    })
                    .collect();

                // One harvest per distinct person, not per credit row.
                let people_ids: std::collections::HashSet<i64> = detail
                    .characters
                    .iter()
                    .filter_map(|c| c.people_id)
                    .collect();
                let people_remote_ids = self.people_remote_ids(people_ids).await;

                let cast: Vec<ProviderCastMember> = detail
                    .characters
                    .into_iter()
                    .map(|c| {
                        let name = c.person_name.unwrap_or_default();
                        let harvest = c
                            .people_id
                            .and_then(|id| people_remote_ids.get(&id).cloned())
                            .unwrap_or_default();
                        let translations = harvest
                            .translations
                            .into_iter()
                            .filter(|t| t.value != name)
                            .collect();
                        ProviderCastMember {
                            provider_id: c.people_id.map(|id| id.to_string()),
                            name,
                            character: c.name,
                            order: c.sort,
                            image_url: Self::absolutize_image_url(c.image),
                            remote_ids: harvest.remote_ids,
                            translations,
                        }
                    })
                    .collect();

                // Landscape artwork: one lenient call; the detail `image` poster
                // survives even if it fails.
                let images = self
                    .fetch_artworks(&format!("movies/{tvdb_id}"), replacement)
                    .await?;
                let title = detail.name.clone().unwrap_or_default();

                Ok(ProviderMetadata {
                    provider_id: provider_id.to_string(),
                    title,
                    year,
                    media_type: ProviderMediaType::Movie,
                    runtime: detail.runtime.map(|r| r as i64),
                    overview: detail.overview,
                    poster_url: Self::absolutize_image_url(detail.image),
                    provider: "tvdb".to_string(),
                    release_date: None,
                    // TVDb's `score` is a raw relevance signal (0-100k), NOT a
                    // /10 rating — never surface it as `vote_average`.
                    vote_average: None,
                    vote_count: None,
                    content_rating: Self::pick_content_rating(&detail.content_ratings),
                    genres,
                    cast,
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                    images,
                    translations: tvdb_translations(detail.translations.as_ref(), "title"),
                    alternate_titles: tvdb_alternate_titles(detail.translations.as_ref()),
                    title_language: tvdb_title_language(
                        detail.name.as_deref(),
                        detail.translations.as_ref(),
                        detail.original_language.as_deref(),
                    ),
                    original_language: detail.original_language.clone(),
                    original_title: tvdb_original_title(
                        detail.translations.as_ref(),
                        detail.original_language.as_deref(),
                    ),
                    ..Default::default()
                })
            }
            ProviderMediaType::Tv => {
                // `meta=episodes` is what makes TVDb embed `episodes[]`; without
                // it the episodes are silently dropped.
                let mut detail: TvdbSeriesExtendedDetail = self
                    .get_json(
                        &format!("series/{tvdb_id}/extended"),
                        &[("meta", "episodes")],
                    )
                    .await
                    .map_err(|e| match e {
                        ProviderError::NotFound(_) => {
                            ProviderError::NotFound(provider_id.to_string())
                        }
                        other => other,
                    })?;
                super::verify_response_id(tvdb_id, detail.id, replacement)?;
                // The extended endpoint's `meta` parameter is single-valued
                // (swagger enum: translations | episodes), so translations are
                // a second lenient call when the episode payload did not
                // already embed them.
                if detail.translations.is_none()
                    && let Some(with_translations) = super::supplement(
                        self.get_json::<TvdbSeriesExtendedDetail>(
                            &format!("series/{tvdb_id}/extended"),
                            &[("meta", "translations")],
                        )
                        .await,
                        replacement,
                    )?
                {
                    super::verify_response_id(tvdb_id, with_translations.id, replacement)?;
                    detail.translations = with_translations.translations;
                }

                let year = detail.year.as_ref().and_then(|y| y.parse::<i64>().ok());

                let genres: Vec<ProviderGenre> = detail
                    .genres
                    .into_iter()
                    .map(|g| ProviderGenre {
                        provider_id: Some(g.id.to_string()),
                        name: g.name,
                        remote_ids: vec![],
                        canonical_key: None,
                    })
                    .collect();

                // One harvest per distinct person, not per credit row.
                let people_ids: std::collections::HashSet<i64> = detail
                    .characters
                    .iter()
                    .filter_map(|c| c.people_id)
                    .collect();
                let people_remote_ids = self.people_remote_ids(people_ids).await;

                let cast: Vec<ProviderCastMember> = detail
                    .characters
                    .into_iter()
                    .map(|c| {
                        let name = c.person_name.unwrap_or_default();
                        let harvest = c
                            .people_id
                            .and_then(|id| people_remote_ids.get(&id).cloned())
                            .unwrap_or_default();
                        let translations = harvest
                            .translations
                            .into_iter()
                            .filter(|t| t.value != name)
                            .collect();
                        ProviderCastMember {
                            provider_id: c.people_id.map(|id| id.to_string()),
                            name,
                            character: c.name,
                            order: c.sort,
                            image_url: Self::absolutize_image_url(c.image),
                            remote_ids: harvest.remote_ids,
                            translations,
                        }
                    })
                    .collect();

                // Group the embedded episodes by season number so each season
                // carries its own. Specials (season 0) are backfilled too: TVDb
                // ships them in the same `meta=episodes` payload, so keeping them
                // costs nothing and lets S00 files match — unlike the TMDb
                // mapper, which skips the extra `season/0` call entirely.
                let mut episodes_by_show: std::collections::HashMap<i64, Vec<ProviderEpisode>> =
                    std::collections::HashMap::new();
                if replacement && (detail.episodes.is_none() || detail.seasons.is_none()) {
                    return Err(ProviderError::ProviderFailure(
                        "missing series inventory".into(),
                    ));
                }
                // Select one order before inspecting keys: alternate orders
                // legitimately reuse season numbers. Do not join translations
                // until every selected episode id has exactly one owner.
                let selected: Vec<_> = detail
                    .seasons
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|s| {
                        let order = s.order.as_ref().and_then(|o| o.id);
                        !matches!(
                            (detail.default_season_type, order),
                            (Some(default), Some(order)) if order != default
                        )
                    })
                    .collect();
                let episodes = detail.episodes.unwrap_or_default();
                if replacement {
                    let mut inventory = crate::inventory::Inventory::new("tvdb");
                    for season in &selected {
                        inventory.season(season.number, Some(&season.id.to_string()), &[])?;
                    }
                    for ep in &episodes {
                        let (Some(season), Some(number)) = (ep.season_number, ep.number) else {
                            return Err(ProviderError::ProviderFailure(
                                "missing episode coordinates".into(),
                            ));
                        };
                        inventory.episode(season, Some(number), Some(&ep.id.to_string()), &[])?;
                    }
                }
                for ep in episodes {
                    let sn = ep.season_number.unwrap_or_default();
                    episodes_by_show
                        .entry(sn)
                        .or_default()
                        .push(ProviderEpisode {
                            season_number: sn,
                            episode_number: ep.number.unwrap_or_default(),
                            name: ep.name,
                            overview: ep.overview,
                            air_date: ep.aired,
                            still_url: Self::absolutize_image_url(ep.image),
                            runtime: ep.runtime.map(|r| r as i64),
                            vote_average: None,
                            vote_count: None,
                            provider_id: Some(ep.id.to_string()),
                            remote_ids: vec![],
                            absolute_number: ep.absolute_number,
                            year: None,
                            finale_type: ep.finale_type,
                            episode_type: None,
                            is_movie: ep.is_movie.map(|v| v != 0),
                            production_code: None,
                            image_type: ep.image_type,
                            translations: tvdb_translations(ep.translations.as_ref(), "title"),
                        });
                }

                self.fill_episode_translations(tvdb_id, &mut episodes_by_show, replacement)
                    .await?;

                let seasons: Vec<ProviderSeason> = {
                    let mut seasons: Vec<ProviderSeason> = Vec::new();
                    for s in selected {
                        let mut provider_season = ProviderSeason {
                            season_number: s.number,
                            provider_id: Some(s.id.to_string()),
                            name: s.name,
                            poster_url: Self::absolutize_image_url(s.image),
                            overview: None,
                            episodes: episodes_by_show.remove(&s.number).unwrap_or_default(),
                            ..Default::default()
                        };
                        // Season trailers live on the per-season extended record
                        // (the series response's `SeasonBaseRecord` carries
                        // none) — one serial, lenient call per season.
                        let fetched = self
                            .get_json::<TvdbSeasonExtendedDetail>(
                                &format!("seasons/{}/extended", s.id),
                                &[],
                            )
                            .await;
                        if let Ok(season_detail) = fetched {
                            super::verify_response_id(
                                &s.id.to_string(),
                                season_detail.id,
                                replacement,
                            )?;
                            if let Some(rows) = season_detail.episodes {
                                provider_season.episode_count = Some(rows.len() as i64);
                                if replacement {
                                    verify_season_inventory(&provider_season, &rows)?;
                                }
                            }
                            provider_season.trailers = season_detail
                                .trailers
                                .into_iter()
                                .map(|t| ProviderTrailer {
                                    name: t.name,
                                    url: t.url,
                                    language: t.language,
                                    runtime: t.runtime,
                                    kind: Some("Trailer".to_owned()),
                                    is_official: None,
                                    provider_id: t.id.map(|id| id.to_string()),
                                    site: None,
                                    published_at: None,
                                })
                                .collect();
                            let mut season_translations =
                                tvdb_translations(season_detail.translations.as_ref(), "name");
                            season_translations.extend(
                                self.fetch_season_translations(
                                    s.id,
                                    &season_detail.name_translations,
                                    &season_detail.overview_translations,
                                    provider_season.name.as_deref(),
                                    provider_season.overview.as_deref(),
                                    replacement,
                                )
                                .await?,
                            );
                            provider_season.translations = season_translations;
                        } else if replacement {
                            fetched?;
                        }
                        seasons.push(provider_season);
                    }
                    if replacement && !episodes_by_show.is_empty() {
                        return Err(ProviderError::ProviderFailure(
                            "missing parent season".into(),
                        ));
                    }
                    seasons
                };

                let remote_ids: Vec<ProviderRemoteId> = detail
                    .remote_ids
                    .into_iter()
                    .filter_map(|r| {
                        r.source_name.map(|source_name| ProviderRemoteId {
                            source: source_name,
                            id: r.id,
                        })
                    })
                    .collect();

                let companies: Vec<ProviderCompany> = detail
                    .companies
                    .into_iter()
                    .filter_map(|c| {
                        c.name.map(|name| ProviderCompany {
                            name,
                            provider_id: c.id.map(|id| id.to_string()),
                            slug: c.slug,
                        })
                    })
                    .collect();

                let content_ratings: Vec<ProviderContentRating> = detail
                    .content_ratings
                    .iter()
                    .filter_map(|c| {
                        c.name.as_ref().map(|rating| ProviderContentRating {
                            rating: rating.clone(),
                            country: c.country.clone(),
                        })
                    })
                    .collect();

                let trailers: Vec<ProviderTrailer> = detail
                    .trailers
                    .into_iter()
                    .map(|t| ProviderTrailer {
                        name: t.name,
                        url: t.url,
                        language: t.language,
                        runtime: t.runtime,
                        kind: Some("Trailer".to_owned()),
                        is_official: None,
                        provider_id: t.id.map(|id| id.to_string()),
                        site: None,
                        published_at: None,
                    })
                    .collect();

                // Landscape artwork: one lenient call; the detail `image` poster
                // survives even if it fails.
                let images = self
                    .fetch_artworks(&format!("series/{tvdb_id}"), replacement)
                    .await?;
                let title = detail.name.clone().unwrap_or_default();

                Ok(ProviderMetadata {
                    provider_id: provider_id.to_string(),
                    title,
                    year,
                    media_type: ProviderMediaType::Tv,
                    runtime: detail.average_runtime.map(|r| r as i64),
                    overview: detail.overview,
                    poster_url: Self::absolutize_image_url(detail.image),
                    provider: "tvdb".to_string(),
                    release_date: detail.first_aired.as_deref().map(str::to_owned),
                    // TVDb's `score` is a relevance signal (0-100k), not a /10
                    // rating — never surface it as `vote_average`; it stays as the
                    // popularity signal on `score` below.
                    vote_average: None,
                    vote_count: None,
                    content_rating: Self::pick_content_rating(&detail.content_ratings),
                    genres,
                    cast,
                    crew: vec![],
                    seasons,
                    artist_credits: vec![],
                    remote_ids,
                    companies,
                    content_ratings,
                    networks: detail
                        .original_network
                        .and_then(|n| {
                            n.name.map(|name| ProviderCompany {
                                name,
                                provider_id: n.id.map(|id| id.to_string()),
                                slug: n.slug,
                            })
                        })
                        .into_iter()
                        .collect(),
                    status: detail.status.and_then(|s| s.name),
                    original_language: detail.original_language.clone(),
                    original_country: detail.original_country,
                    first_aired: detail.first_aired.as_deref().map(str::to_owned),
                    last_aired: detail.last_aired,
                    next_aired: detail.next_aired,
                    average_runtime: detail.average_runtime.map(|r| r as i64),
                    slug: detail.slug,
                    score: detail.score,
                    trailers,
                    images,
                    translations: tvdb_translations(detail.translations.as_ref(), "title"),
                    alternate_titles: tvdb_alternate_titles(detail.translations.as_ref()),
                    title_language: tvdb_title_language(
                        detail.name.as_deref(),
                        detail.translations.as_ref(),
                        detail.original_language.as_deref(),
                    ),
                    original_title: tvdb_original_title(
                        detail.translations.as_ref(),
                        detail.original_language.as_deref(),
                    ),
                    ..Default::default()
                })
            }
            // Unreachable in practice (the prefix parse above only yields Movie
            // or Tv), but an explicit error beats a panic if a variant is added.
            _ => Err(ProviderError::ProviderFailure(
                "unsupported media type for TVDb details".into(),
            )),
        }
    }
}

fn verify_season_inventory(
    season: &ProviderSeason,
    rows: &[TvdbEpisode],
) -> Result<(), ProviderError> {
    let mut expected: std::collections::HashMap<_, _> = season
        .episodes
        .iter()
        .filter_map(|ep| {
            Some((
                ep.provider_id.as_deref()?.parse::<i64>().ok()?,
                ep.episode_number,
            ))
        })
        .collect();
    if expected.len() != season.episodes.len()
        || rows.len() != expected.len()
        || rows.iter().any(|ep| {
            ep.season_number.is_some_and(|n| n != season.season_number)
                || expected
                    .remove(&ep.id)
                    .is_none_or(|number| ep.number.is_some_and(|n| n != number))
        })
    {
        return Err(ProviderError::ProviderFailure(
            "contradictory TVDb season inventory".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{
        body_json, header, method, path, query_param, query_param_is_missing,
    };
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn login_success_body() -> serde_json::Value {
        serde_json::json!({
            "data": {
                "token": "eyJhbGciOiJIUzI1NiJ9.test-token"
            },
            "status": "success"
        })
    }

    fn movie_search_body() -> serde_json::Value {
        serde_json::json!({
            "data": [
                {
                    "tvdb_id": "12345",
                    "name": "Example Title",
                    "type": "movie",
                    "year": "2010",
                    "image_url": "https://artworks.thetvdb.com/poster.jpg",
                    "overview": "Cobb, a skilled thief who commits corporate espionage."
                }
            ],
            "status": "success"
        })
    }

    fn series_search_body() -> serde_json::Value {
        serde_json::json!({
            "data": [
                {
                    "tvdb_id": "67890",
                    "name": "Example Title",
                    "type": "series",
                    "year": "2008",
                    "image_url": "https://artworks.thetvdb.com/poster.jpg",
                    "overview": "A high school chemistry teacher diagnosed with cancer."
                }
            ],
            "status": "success"
        })
    }

    fn empty_search_body() -> serde_json::Value {
        serde_json::json!({
            "data": [],
            "status": "success"
        })
    }

    fn movie_detail_body() -> serde_json::Value {
        serde_json::json!({
            "data": {
                "name": "Example Title",
                "year": "2010",
                "runtime": 148,
                "image": "https://artworks.thetvdb.com/poster.jpg",
                "score": 8.4,
                "contentRatings": [
                    {"id": 245, "name": "PG-13", "country": "USA", "contentType": "movie"}
                ]
            },
            "status": "success"
        })
    }

    fn series_detail_body() -> serde_json::Value {
        serde_json::json!({
            "data": {
                "name": "Example Title",
                "year": "2008",
                "firstAired": "2008-01-20",
                "averageRuntime": 47,
                "image": "https://artworks.thetvdb.com/series-poster.jpg",
                "score": 8.9,
                "slug": "example_title",
                "contentRatings": [
                    {"id": 246, "name": "TV-MA", "country": "USA", "contentType": "series"}
                ],
                "remoteIds": [
                    {"id": "tt0903747", "type": 2, "sourceName": "IMDB"},
                    {"id": "1396", "type": 12, "sourceName": "TheMovieDB.com"}
                ],
                "defaultSeasonType": 1,
                "seasons": [
                    {"id": 2, "number": 1, "name": "Alternate order", "type": {"id": 2}},
                    {"id": 1, "number": 1, "name": "Season 1", "type": {"id": 1}, "image": "https://artworks.thetvdb.com/s1.jpg"}
                ],
                "episodes": [
                    {"id": 101, "name": "Pilot", "overview": "A teacher turns to crime.",
                     "aired": "2008-01-20", "runtime": 58, "image": "https://artworks.thetvdb.com/e101.jpg",
                     "imageType": 11, "seasonNumber": 1, "number": 1, "absoluteNumber": 1,
                     "finaleType": null}
                ]
            },
            "status": "success"
        })
    }

    fn artwork_types_body() -> serde_json::Value {
        serde_json::json!({
            "data": [
                {"id": 1, "name": "poster"},
                {"id": 2, "name": "background"}
            ],
            "status": "success"
        })
    }

    /// Artworks: poster (type 1), backdrop (type 2) and a banner with an unknown
    /// type id (3) that the mapper must drop.
    fn artworks_body() -> serde_json::Value {
        serde_json::json!({
            "data": [
                {"id": 1, "image": "https://artworks.thetvdb.com/poster.jpg",
                 "imageType": 1, "score": 7.0, "width": 500, "height": 750,
                 "language": "eng"},
                {"id": 2, "image": "https://artworks.thetvdb.com/backdrop.jpg",
                 "imageType": 2, "score": 9.5, "width": 1920, "height": 1080,
                 "language": "eng"},
                {"id": 3, "image": "https://artworks.thetvdb.com/banner.jpg",
                 "imageType": 3, "score": 5.0}
            ],
            "status": "success"
        })
    }

    /// v4 artwork paths are RELATIVE to the CDN (`/banners/...`) and must be
    /// absolutized before storage, or the image service's fetch fails.
    #[test]
    fn absolutize_image_url_prefixes_relative_cdn_paths() {
        assert_eq!(
            TvdbProvider::absolutize_image_url(Some("/banners/episodes/72227/78314.jpg".into())),
            Some("https://artworks.thetvdb.com/banners/episodes/72227/78314.jpg".into())
        );
        // Absolute URLs pass through unchanged.
        assert_eq!(
            TvdbProvider::absolutize_image_url(Some(
                "https://artworks.thetvdb.com/poster.jpg".into()
            )),
            Some("https://artworks.thetvdb.com/poster.jpg".into())
        );
        assert_eq!(TvdbProvider::absolutize_image_url(None), None);
    }

    /// Character records carry `"image": ""` for people without photos; that
    /// must become no-image rather than a `""` that breaks the origin fetch.
    /// Relative CDN paths are still prefixed and absolute URLs still pass through.
    #[test]
    fn absolutize_image_url_treats_empty_as_none() {
        assert_eq!(TvdbProvider::absolutize_image_url(Some("".into())), None);
        assert_eq!(TvdbProvider::absolutize_image_url(Some("  ".into())), None);
        assert_eq!(
            TvdbProvider::absolutize_image_url(Some("/banners/episodes/72227/78314.jpg".into())),
            Some("https://artworks.thetvdb.com/banners/episodes/72227/78314.jpg".into())
        );
        assert_eq!(
            TvdbProvider::absolutize_image_url(Some(
                "https://artworks.thetvdb.com/poster.jpg".into()
            )),
            Some("https://artworks.thetvdb.com/poster.jpg".into())
        );
    }

    /// Set up a mock server and a `TvdbProvider` pointed at it. The provider has
    /// a pre-set token so the lazy login issues no real HTTP request.
    async fn mock_setup() -> (MockServer, TvdbProvider) {
        let server = MockServer::start().await;
        let client = crate::http_client::build_test_http_client();
        let base = format!("{}/v4", server.uri());
        let provider = TvdbProvider::with_mock_base(TvdbMockBaseConfig {
            api_key: "test-api-key".into(),
            client,
            token: "test-bearer-token".into(),
            base_url: base,
        });
        (server, provider)
    }

    /// Create a mock-based provider with no pre-set token, so lazy login is
    /// exercised.
    async fn mock_setup_unauthenticated() -> (MockServer, TvdbProvider) {
        let server = MockServer::start().await;
        let client = crate::http_client::build_test_http_client();
        let base = format!("{}/v4", server.uri());
        let provider = TvdbProvider {
            client,
            api_key: "test-api-key".into(),
            token: Mutex::new(None),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            artwork_types_cache: std::sync::Mutex::new(None),
            base_url: Some(base),
        };
        (server, provider)
    }

    #[tokio::test]
    async fn tvdb_canonical_provider_id_scopes_bare_ids_and_passes_through_scoped() {
        let (server, provider) = mock_setup_unauthenticated().await;
        println!("{server:?}"); // keep the server bound for the provider's lifetime
        assert_eq!(
            provider.canonical_provider_id("12345", &LibraryType::Movie),
            "tvdb-movie-12345"
        );
        assert_eq!(
            provider.canonical_provider_id("67890", &LibraryType::Tv),
            "tvdb-tv-67890"
        );
        // Already-scoped ids pass through unchanged.
        assert_eq!(
            provider.canonical_provider_id("tvdb-movie-12345", &LibraryType::Tv),
            "tvdb-movie-12345"
        );
        assert_eq!(
            provider.canonical_provider_id("tvdb-tv-67890", &LibraryType::Movie),
            "tvdb-tv-67890"
        );
        // Non-movie/tv library types fall back to identity.
        assert_eq!(
            provider.canonical_provider_id("12345", &LibraryType::Music),
            "12345"
        );
    }
    #[tokio::test]
    async fn tvdb_login_successful_token_exchange() {
        let (server, provider) = mock_setup_unauthenticated().await;

        // Mount the login endpoint mock.
        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .and(body_json(serde_json::json!({"apikey": "test-api-key"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(login_success_body()))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Example Title"))
            .and(header(
                "Authorization",
                "Bearer eyJhbGciOiJIUzI1NiJ9.test-token",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search should succeed after login");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tvdb-movie-12345");
    }

    #[tokio::test]
    async fn tvdb_login_failure_returns_invalid_credentials() {
        let (server, provider) = mock_setup_unauthenticated().await;

        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .and(body_json(serde_json::json!({"apikey": "test-api-key"})))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;

        let err = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect_err("should error on failed login");

        assert!(
            matches!(&err, ProviderError::InvalidCredentials(msg) if msg.contains("invalid API key")),
            "expected InvalidCredentials, got {err:?}"
        );
    }

    /// The startup probe must surface a bad key as `InvalidCredentials` — so the
    /// service builder can disable the provider and warn — rather than letting
    /// it fail lazily on the first enrichment.
    #[tokio::test]
    async fn tvdb_validate_credentials_rejects_bad_key() {
        let (server, provider) = mock_setup_unauthenticated().await;

        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .and(body_json(serde_json::json!({"apikey": "test-api-key"})))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;

        let err = provider
            .validate_credentials()
            .await
            .expect_err("bad key must fail the probe");
        assert!(
            matches!(&err, ProviderError::InvalidCredentials(_)),
            "expected InvalidCredentials, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tvdb_validate_credentials_accepts_valid_key() {
        let (server, provider) = mock_setup_unauthenticated().await;

        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .and(body_json(serde_json::json!({"apikey": "test-api-key"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(login_success_body()))
            .mount(&server)
            .await;

        provider
            .validate_credentials()
            .await
            .expect("valid key must pass the probe");
    }

    #[tokio::test]
    async fn tvdb_search_movie_returns_expected_results() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Example Title"))
            .and(query_param("type", "movie"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tvdb-movie-12345");
        assert_eq!(results[0].title, "Example Title");
        assert_eq!(results[0].year, Some(2010));
        assert_eq!(results[0].media_type, ProviderMediaType::Movie);
        assert_eq!(
            results[0].poster_url.as_deref(),
            Some("https://artworks.thetvdb.com/poster.jpg")
        );
    }

    #[tokio::test]
    async fn tvdb_search_tv_returns_expected_results() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Example Title"))
            .and(query_param("type", "series"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(series_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Example Title", &LibraryType::Tv)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tvdb-tv-67890");
        assert_eq!(results[0].title, "Example Title");
        assert_eq!(results[0].year, Some(2008));
        assert_eq!(results[0].media_type, ProviderMediaType::Tv);
        assert_eq!(
            results[0].poster_url.as_deref(),
            Some("https://artworks.thetvdb.com/poster.jpg")
        );
    }

    #[tokio::test]
    async fn tvdb_search_empty_results_for_unknown_query() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "xyznonexistent"))
            .respond_with(ResponseTemplate::new(200).set_body_json(empty_search_body()))
            .mount(&server)
            .await;

        let err = provider
            .search("xyznonexistent", &LibraryType::Movie)
            .await
            .expect_err("empty results should return NotFound");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "xyznonexistent"),
            "expected NotFound with query string, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tvdb_search_returns_not_found_for_404() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "unknown"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;

        let err = provider
            .search("unknown", &LibraryType::Movie)
            .await
            .expect_err("should error on 404");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg.contains("404")),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tvdb_search_returns_invalid_credential_for_401() {
        let (server, provider) = mock_setup().await;

        // The first request 401s with the initial token; the auto-refresh logs
        // in again and the retry with the new token succeeds.
        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .respond_with(ResponseTemplate::new(200).set_body_json(login_success_body()))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Example Title"))
            .and(header(
                "Authorization",
                "Bearer eyJhbGciOiJIUzI1NiJ9.test-token",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search should succeed after token refresh");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tvdb-movie-12345");
    }

    #[tokio::test]
    async fn tvdb_search_returns_rate_limited_for_429() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .respond_with(ResponseTemplate::new(429))
            .mount(&server)
            .await;

        let err = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect_err("should error on 429");

        assert!(
            matches!(&err, ProviderError::RateLimited(msg) if msg.contains("rate limit")),
            "expected RateLimited(rate limit), got {err:?}"
        );
    }

    #[tokio::test]
    async fn tvdb_search_malformed_response_does_not_panic() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .respond_with(ResponseTemplate::new(200).set_body_string("not valid json at all"))
            .mount(&server)
            .await;

        let err = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect_err("should error on malformed response");

        assert!(
            matches!(&err, ProviderError::ProviderFailure(msg) if msg.contains("failed to parse")),
            "expected ProviderFailure(parse error), got {err:?}"
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_movie_returns_full_metadata() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/12345/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_detail_body()))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-movie-12345")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tvdb-movie-12345");
        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(2010));
        assert_eq!(meta.media_type, ProviderMediaType::Movie);
        assert_eq!(meta.runtime, Some(148));
        assert_eq!(meta.content_rating.as_deref(), Some("PG-13"));
        // A relevance signal, not a /10 rating — never `vote_average`.
        assert_eq!(meta.vote_average, None);
        assert_eq!(meta.provider, "tvdb");
        // Poster URL should be present.
        let poster = meta.poster_url.expect("poster_url should be present");
        assert!(poster.starts_with("https://artworks.thetvdb.com"));
    }

    /// `GET /movies/{id}/extended` returns `"contentRatings": null` (and
    /// `"genres"`/`"characters"` null) for movies — an explicit JSON null must
    /// deserialize as an empty default instead of aborting the detail fetch.
    #[tokio::test]
    async fn tvdb_fetch_details_movie_tolerates_null_list_fields() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/12345/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "name": "Example Title",
                    "year": "2010",
                    "runtime": 148,
                    "image": "https://artworks.thetvdb.com/poster.jpg",
                    "score": 8.4,
                    "contentRatings": null,
                    "genres": null,
                    "characters": null
                },
                "status": "success"
            })))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-movie-12345")
            .await
            .expect("fetch_details should succeed with null list fields");

        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.content_rating, None);
        assert!(meta.genres.is_empty());
        assert!(meta.cast.is_empty());
    }

    #[tokio::test]
    async fn replacement_aborts_when_series_translation_request_fails() {
        let (server, provider) = mock_setup().await;
        let mut body = series_detail_body();
        body["data"]["id"] = serde_json::json!(67890);
        Mock::given(path("/v4/series/67890/extended"))
            .and(query_param("meta", "episodes"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
        Mock::given(path("/v4/series/67890/extended"))
            .and(query_param("meta", "translations"))
            .respond_with(ResponseTemplate::new(503))
            .expect(1)
            .mount(&server)
            .await;
        assert!(
            provider
                .fetch_replacement("tvdb-tv-67890", "en")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_tv_returns_full_metadata() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/series/67890/extended"))
            .and(query_param("meta", "episodes"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(series_detail_body()))
            .mount(&server)
            .await;

        // Season trailers need the per-season extended record — one call each.
        Mock::given(method("GET"))
            .and(path("/v4/seasons/1/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "id": 1,
                    "number": 1,
                    "trailers": [
                        {"id": 5555, "name": "Season 1 Trailer",
                         "url": "https://www.youtube.com/watch?v=breakingbad",
                         "language": "eng", "runtime": 120}
                    ]
                }
            })))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-tv-67890")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tvdb-tv-67890");
        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(2008));
        assert_eq!(meta.media_type, ProviderMediaType::Tv);
        assert_eq!(meta.runtime, Some(47));
        assert_eq!(meta.content_rating.as_deref(), Some("TV-MA"));
        assert_eq!(meta.release_date.as_deref(), Some("2008-01-20"));
        // A relevance signal, not a /10 rating — never `vote_average`; the
        // series `score` stays as the popularity signal.
        assert_eq!(meta.vote_average, None);
        assert_eq!(meta.provider, "tvdb");
        assert_eq!(meta.slug.as_deref(), Some("example_title"));

        // The series' remoteIds (IMDB + TheMovieDB.com) feed the id registry.
        assert_eq!(
            meta.remote_ids,
            vec![
                crate::ProviderRemoteId {
                    source: "IMDB".to_owned(),
                    id: "tt0903747".to_owned(),
                },
                crate::ProviderRemoteId {
                    source: "TheMovieDB.com".to_owned(),
                    id: "1396".to_owned(),
                },
            ]
        );

        // Episodes must ride along with their season.
        assert_eq!(meta.seasons.len(), 1);
        assert_eq!(meta.seasons[0].episodes.len(), 1);
        let ep = &meta.seasons[0].episodes[0];
        assert_eq!(ep.season_number, 1);
        assert_eq!(ep.episode_number, 1);
        assert_eq!(ep.name.as_deref(), Some("Pilot"));
        assert_eq!(ep.air_date.as_deref(), Some("2008-01-20"));
        assert_eq!(ep.absolute_number, Some(1));
        assert_eq!(ep.provider_id.as_deref(), Some("101"));

        // Season-1 trailer from the per-season extended call.
        assert_eq!(meta.seasons[0].trailers.len(), 1);
        assert_eq!(
            meta.seasons[0].trailers[0].name.as_deref(),
            Some("Season 1 Trailer")
        );
        assert_eq!(
            meta.seasons[0].trailers[0].url.as_deref(),
            Some("https://www.youtube.com/watch?v=breakingbad")
        );
        assert_eq!(
            meta.seasons[0].trailers[0].provider_id.as_deref(),
            Some("5555")
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_movie_harvests_backdrop_artwork() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/12345/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_detail_body()))
            .mount(&server)
            .await;

        // The artwork-type map is fetched once, not once per artwork record.
        Mock::given(method("GET"))
            .and(path("/v4/artwork/types"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(artwork_types_body()))
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/12345/artworks"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(artworks_body()))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-movie-12345")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tvdb-movie-12345");
        assert_eq!(meta.title, "Example Title");

        // Poster + backdrop from the artworks endpoint; the banner with the
        // unknown type id is dropped.
        assert_eq!(meta.images.len(), 2);
        assert_eq!(
            meta.images[0],
            crate::ProviderImage {
                url: "https://artworks.thetvdb.com/poster.jpg".to_owned(),
                image_type: Some("poster".to_owned()),
                width: Some(500),
                height: Some(750),
                language: Some("eng".to_owned()),
                score: Some(7.0),
            }
        );
        assert_eq!(
            meta.images[1],
            crate::ProviderImage {
                url: "https://artworks.thetvdb.com/backdrop.jpg".to_owned(),
                image_type: Some("backdrop".to_owned()),
                width: Some(1920),
                height: Some(1080),
                language: Some("eng".to_owned()),
                score: Some(9.5),
            }
        );
        assert!(
            meta.images.iter().all(|i| !i.url.contains("banner")),
            "banner artwork must be skipped"
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_series_harvests_backdrop_artwork() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/series/67890/extended"))
            .and(query_param("meta", "episodes"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(series_detail_body()))
            .mount(&server)
            .await;

        // The per-season call needs a response too (it is lenient either way).
        Mock::given(method("GET"))
            .and(path("/v4/seasons/1/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "id": 1,
                    "number": 1,
                    "trailers": [
                        {"id": 5555, "name": "Season 1 Trailer",
                         "url": "https://www.youtube.com/watch?v=breakingbad",
                         "language": "eng", "runtime": 120}
                    ]
                }
            })))
            .mount(&server)
            .await;

        // The artwork-type map is fetched once and cached for later items.
        Mock::given(method("GET"))
            .and(path("/v4/artwork/types"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(artwork_types_body()))
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v4/series/67890/artworks"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(artworks_body()))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-tv-67890")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tvdb-tv-67890");
        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.media_type, ProviderMediaType::Tv);

        // Poster + backdrop from the artworks endpoint; the banner is dropped.
        assert_eq!(meta.images.len(), 2);
        assert_eq!(
            meta.images[0],
            crate::ProviderImage {
                url: "https://artworks.thetvdb.com/poster.jpg".to_owned(),
                image_type: Some("poster".to_owned()),
                width: Some(500),
                height: Some(750),
                language: Some("eng".to_owned()),
                score: Some(7.0),
            }
        );
        assert_eq!(
            meta.images[1],
            crate::ProviderImage {
                url: "https://artworks.thetvdb.com/backdrop.jpg".to_owned(),
                image_type: Some("backdrop".to_owned()),
                width: Some(1920),
                height: Some(1080),
                language: Some("eng".to_owned()),
                score: Some(9.5),
            }
        );
        assert!(
            meta.images.iter().all(|i| !i.url.contains("banner")),
            "banner artwork must be skipped"
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_returns_not_found_for_unknown_id() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/99999999/extended"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;

        let err = provider
            .fetch_details("tvdb-movie-99999999")
            .await
            .expect_err("should error on unknown ID");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "tvdb-movie-99999999"),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_returns_not_found_for_malformed_provider_id() {
        let (_, provider) = mock_setup().await;

        // An unrecognised prefix — no HTTP request should be made.
        let err = provider
            .fetch_details("not-a-tvdb-id")
            .await
            .expect_err("should error on unknown prefix");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "not-a-tvdb-id"),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tvdb_fetch_details_tv_harvests_people_remote_ids() {
        let (server, provider) = mock_setup().await;

        // A duplicate peopleId proves the dedupe — one call per distinct person.
        Mock::given(method("GET"))
            .and(path("/v4/series/67890/extended"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "name": "Example Title",
                    "year": "2008",
                    "genres": [
                        {"id": 18, "name": "Drama"}
                    ],
                    "characters": [
                        {"peopleId": 10, "personName": "Bryan Cranston", "name": "Walter White"},
                        {"peopleId": 11, "personName": "Aaron Paul", "name": "Jesse Pinkman"},
                        {"peopleId": 10, "personName": "Bryan Cranston", "name": "Walter White"}
                    ]
                },
                "status": "success"
            })))
            .mount(&server)
            .await;

        // Person-extended records carry the cross-provider remoteIds.
        Mock::given(method("GET"))
            .and(path("/v4/people/10/extended"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "remoteIds": [
                        {"id": "tt0903747", "type": 2, "sourceName": "IMDB"}
                    ]
                },
                "status": "success"
            })))
            .mount(&server)
            .await;

        // Person 11 is NOT mocked → its ids stay empty, no error.

        let meta = provider
            .fetch_details("tvdb-tv-67890")
            .await
            .expect("fetch_details should succeed");

        // The same person appears twice — both rows carry the IMDb id.
        assert_eq!(meta.cast.len(), 3);
        assert_eq!(
            meta.cast[0].remote_ids,
            vec![crate::ProviderRemoteId {
                source: "IMDB".to_owned(),
                id: "tt0903747".to_owned(),
            }]
        );
        assert_eq!(meta.cast[2].remote_ids, meta.cast[0].remote_ids);
        assert!(meta.cast[1].remote_ids.is_empty());
        assert_eq!(meta.genres.len(), 1);
        assert!(meta.genres[0].remote_ids.is_empty());
    }

    #[tokio::test]
    async fn tvdb_fetch_details_tv_harvests_localized_episode_season_and_people() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/series/67890/extended"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "name": "Example Title",
                    "year": "2008",
                    "seasons": [{"id": 1, "number": 1, "name": "Season 1"}],
                    "episodes": [{
                        "id": 101, "name": "Pilot", "overview": "Base overview",
                        "seasonNumber": 1, "number": 1
                    }],
                    "characters": [
                        {"peopleId": 10, "personName": "Bryan Cranston", "name": "Walter White"}
                    ]
                },
                "status": "success"
            })))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v4/series/67890/episodes/default/ara"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {"episodes": [{"id": 101, "name": "الحلقة الأولى", "overview": "نظرة عامة"}]}
            })))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v4/seasons/1/extended"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "id": 1,
                    "nameTranslations": ["spa,ara,eng"],
                    "overviewTranslations": ["ara,eng"]
                }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v4/seasons/1/translations/ara"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {"name": "الموسم الأول", "overview": "نظرة عامة على الموسم"}
            })))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v4/people/10/extended"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {"nameTranslations": ["ara", "eng"], "remoteIds": []}
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v4/people/10/translations/ara"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {"name": "براين كرانستون"}
            })))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-tv-67890")
            .await
            .expect("fetch_details should succeed");

        assert!(meta.seasons[0].translations.iter().any(|t| {
            t.language == "ar" && t.field == "name" && t.value == "الموسم الأول"
        }));
        assert!(meta.seasons[0].translations.iter().any(|t| {
            t.language == "ar" && t.field == "overview" && t.value == "نظرة عامة على الموسم"
        }));
        let ep = &meta.seasons[0].episodes[0];
        assert!(ep.translations.iter().any(|t| {
            t.language == "ar" && t.field == "title" && t.value == "الحلقة الأولى"
        }));
        assert!(ep.translations.iter().any(|t| {
            t.language == "ar" && t.field == "overview" && t.value == "نظرة عامة"
        }));
        assert!(meta.cast[0].translations.iter().any(|t| {
            t.language == "ar" && t.field == "name" && t.value == "براين كرانستون"
        }));
    }

    #[tokio::test]
    async fn tvdb_auto_token_refresh_on_expired_token() {
        let (server, provider) = mock_setup().await;

        // The initial token 401s; the auto-refresh logs in again and the retry
        // with the new token succeeds.
        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(header("Authorization", "Bearer test-bearer-token"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/v4/login"))
            .respond_with(ResponseTemplate::new(200).set_body_json(login_success_body()))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Example Title"))
            .and(header(
                "Authorization",
                "Bearer eyJhbGciOiJIUzI1NiJ9.test-token",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search should succeed after auto-refresh");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tvdb-movie-12345");
    }

    #[tokio::test]
    async fn tvdb_search_through_trait_object_works() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Example Title"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let results = trait_obj
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search through trait object should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Example Title");
        assert_eq!(results[0].provider_id, "tvdb-movie-12345");
    }

    #[tokio::test]
    async fn tvdb_fetch_details_through_trait_object_works() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/v4/movies/12345/extended"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_detail_body()))
            .mount(&server)
            .await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let meta = trait_obj
            .fetch_details("tvdb-movie-12345")
            .await
            .expect("fetch_details through trait object should succeed");

        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(2010));
        assert_eq!(meta.content_rating.as_deref(), Some("PG-13"));
    }
    #[test]
    fn parses_tvdb_translations_and_aliases() {
        let tr: TvdbTranslations = serde_json::from_value(serde_json::json!({
            "nameTranslations": [
                {"language": "ara", "name": "صراع العروش", "aliases": ["Game of Thrones"]},
                {"language": "jpn", "name": "ゲーム・オブ・スローンズ"}
            ],
            "overviewTranslations": [
                {"language": "ara", "overview": "نظرة عامة"}
            ]
        }))
        .expect("translations");
        let vals = tvdb_translations(Some(&tr), "title");
        assert!(
            vals.iter()
                .any(|t| t.language == "ar" && t.value == "صراع العروش")
        );
        assert!(
            vals.iter()
                .any(|t| t.language == "ar" && t.field == "overview")
        );
        assert!(!vals.iter().any(|t| t.language == "ja"));
        let alts = tvdb_alternate_titles(Some(&tr));
        assert!(
            alts.iter()
                .any(|a| a.title == "Game of Thrones" && a.language.as_deref() == Some("ar"))
        );
    }
    #[test]
    fn maps_tvdb_language_codes_to_supported_languages() {
        assert_eq!(supported_language_from_tvdb_code("ara"), Some("ar"));
        assert_eq!(supported_language_from_tvdb_code("deu"), Some("de"));
        assert_eq!(supported_language_from_tvdb_code("spa"), Some("es"));
        assert_eq!(supported_language_from_tvdb_code("fre"), Some("fr"));
        assert_eq!(supported_language_from_tvdb_code("por"), Some("pt"));
        assert_eq!(supported_language_from_tvdb_code("jpn"), None);
    }

    #[tokio::test]
    async fn tvdb_search_with_year_falls_back_to_unfiltered_when_empty() {
        let (server, provider) = mock_setup().await;
        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Example Title"))
            .and(query_param("type", "movie"))
            .and(query_param("year", "2020"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [],
                "status": "success"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Example Title"))
            .and(query_param("type", "movie"))
            .and(query_param_is_missing("year"))
            .respond_with(ResponseTemplate::new(200).set_body_json(movie_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search_with_filters("Example Title", &LibraryType::Movie, "en", Some(2020))
            .await
            .expect("search");
        assert_eq!(results[0].year, Some(2010));
    }

    #[tokio::test]
    async fn tvdb_search_forwards_year_filter() {
        let (server, provider) = mock_setup().await;
        Mock::given(method("GET"))
            .and(path("/v4/search"))
            .and(query_param("query", "Vikings"))
            .and(query_param("type", "series"))
            .and(query_param("year", "2013"))
            .respond_with(ResponseTemplate::new(200).set_body_json(series_search_body()))
            .mount(&server)
            .await;
        let results = provider
            .search_with_filters("Vikings", &LibraryType::Tv, "ar", Some(2013))
            .await
            .expect("search");
        assert_eq!(results.len(), 1);
    }

    #[tokio::test]
    async fn replacement_reconciles_season_inventory_and_all_translation_pages() {
        use serde_json::json;
        for scenario in [
            "complete",
            "contradiction",
            "wrong-slot",
            "failed-page",
            "unknown",
            "short",
        ] {
            let (server, provider) = mock_setup().await;
            let one = json!({"id":7,"seasonNumber":1,"number":1,"name":"First"});
            let two = json!({"id":8,"seasonNumber":1,"number":2,"name":"Second"});
            let rows = if scenario == "contradiction" {
                json!([one])
            } else if scenario == "wrong-slot" {
                json!([one,{"id":8,"seasonNumber":1,"number":3}])
            } else {
                json!([one, two])
            };
            for (endpoint, data) in [
                (
                    "/v4/series/42/extended",
                    json!({"id":42,"name":"Example","translations":{},"seasons":[{"id":11,"number":1}],"episodes":rows}),
                ),
                (
                    "/v4/seasons/11/extended",
                    json!({"id":11,"episodes":[one,two]}),
                ),
                ("/v4/artwork/types", json!([])),
                ("/v4/series/42/artworks", json!([])),
            ] {
                Mock::given(path(endpoint))
                    .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":data})))
                    .mount(&server)
                    .await;
            }
            for lang in mariner_types::SUPPORTED_METADATA_LANGUAGES {
                let Some(code) = tvdb_language_code(lang) else {
                    continue;
                };
                let endpoint = format!("/v4/series/42/episodes/default/{code}");
                let more = scenario != "contradiction" && code != "ara" && code != "fra";
                let first_rows = match (scenario, code) {
                    ("unknown", _) => json!([{"id":999}]),
                    (_, "ara") => json!([]),
                    (_, "fra") => json!([{"id":7,"name":null}]),
                    _ => json!([one]),
                };
                let total = if more {
                    2
                } else if code == "ara" {
                    0
                } else {
                    1
                };
                let first = json!({
                    "data":{"episodes":first_rows},
                    "links":{"next":more.then_some("next"),"total_items":if scenario=="short" {3} else {total}}
                });
                Mock::given(path(endpoint.clone()))
                    .and(query_param("page", "0"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(first))
                    .mount(&server)
                    .await;
                let second = if scenario == "failed-page" {
                    ResponseTemplate::new(503)
                } else {
                    ResponseTemplate::new(200).set_body_json(json!({"data":{"episodes":[{"id":8,"name":"Zweite"}]},"links":{"next":null,"total_items":2}}))
                };
                Mock::given(path(endpoint))
                    .and(query_param("page", "1"))
                    .respond_with(second)
                    .mount(&server)
                    .await;
            }
            let result = provider.fetch_replacement("tvdb-tv-42", "en").await;
            match scenario {
                "complete" => assert!(
                    result.unwrap().seasons[0].episodes[1]
                        .translations
                        .iter()
                        .any(|t| t.language == "de" && t.value == "Zweite")
                ),
                "contradiction" | "wrong-slot" => assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("contradictory TVDb season")
                ),
                "unknown" => assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("unknown TVDb localized")
                ),
                "short" => assert!(result.unwrap_err().to_string().contains("total changed")),
                _ => assert!(result.unwrap_err().to_string().contains("503")),
            }
        }
    }

    #[tokio::test]
    async fn tvdb_bulk_episode_translations_skips_untranslated_and_base_duplicates() {
        let (server, provider) = mock_setup().await;
        for (code, name, overview) in [
            ("eng", "Episode 1", "Base overview"),
            ("ara", "حلقة عربية", "نظرة عامة"),
            ("deu", "Episode 1", "Base overview"),
        ] {
            Mock::given(method("GET"))
                .and(path(format!("/v4/series/260449/episodes/default/{code}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "data": {
                        "episodes": [{
                            "id": 7,
                            "name": name,
                            "overview": overview
                        }]
                    }
                })))
                .mount(&server)
                .await;
        }
        let mut episodes_by_show = std::collections::HashMap::from([(
            1_i64,
            vec![ProviderEpisode {
                season_number: 1,
                episode_number: 1,
                name: Some("Episode 1".to_owned()),
                overview: Some("Base overview".to_owned()),
                provider_id: Some("7".to_owned()),
                ..Default::default()
            }],
        )]);
        provider
            .fill_episode_translations("260449", &mut episodes_by_show, false)
            .await
            .unwrap();
        let ep = &episodes_by_show.get(&1).expect("season")[0];
        assert!(
            ep.translations
                .iter()
                .any(|t| t.language == "ar" && t.field == "title" && t.value == "حلقة عربية")
        );
        assert!(
            ep.translations
                .iter()
                .any(|t| t.language == "en" && t.field == "title" && t.value == "Episode 1")
        );
        // German returned the English fallback; it must not be stored as a translation.
        assert!(!ep.translations.iter().any(|t| t.language == "de"));
    }
    #[tokio::test]
    async fn tvdb_uses_original_language_for_title_language() {
        let (server, provider) = mock_setup().await;
        Mock::given(method("GET"))
            .and(path("/v4/movies/296671/extended"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": {
                    "name": "حلق حوش",
                    "originalLanguage": "ara",
                    "year": "1997",
                    "translations": {
                        "nameTranslations": [
                            {"language": "ara", "name": "حلق حوش"},
                            {"language": "eng", "name": "HalaQ Housh"}
                        ]
                    }
                },
                "status": "success"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v4/movies/296671/artworks"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [],
                "status": "success"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v4/artwork/types"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [],
                "status": "success"
            })))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tvdb-movie-296671")
            .await
            .expect("fetch details");
        assert_eq!(meta.title, "حلق حوش");
        assert_eq!(meta.title_language.as_deref(), Some("ar"));
        assert_eq!(meta.original_language.as_deref(), Some("ara"));
        assert_eq!(meta.original_title.as_deref(), Some("حلق حوش"));
    }
}
