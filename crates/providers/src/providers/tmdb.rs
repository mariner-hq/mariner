//! TMDb metadata provider.
//!
//! Implements [`MatchProvider`] against The Movie Database (TMDb) v3 API.
//!
//! # Authentication
//!
//! TMDb uses an **API Read Access Token** sent as a `Bearer` token in the
//! `Authorization` header (the recommended default auth method per TMDb docs).
//! A plain API key (v3 `api_key` query parameter) is also supported but not
//! used here — the Bearer token is a single credential that works across both
//! v3 and v4 endpoints.
//!
//! Source: <https://developer.themoviedb.org/docs/authentication-application>
//!
//! # Endpoints used
//!
//! | Operation | Endpoint |
//! |---|---|
//! | Search movies | `GET /3/search/movie?query={query}` |
//! | Search TV | `GET /3/search/tv?query={query}` |
//! | Movie details | `GET /3/movie/{movie_id}` |
//! | TV details | `GET /3/tv/{series_id}` |
//! | Movie content rating | `GET /3/movie/{movie_id}/release_dates` |
//! | TV content rating | `GET /3/tv/{series_id}/content_ratings` |
//!
//! Source: <https://developer.themoviedb.org/reference/search-movie>
//! Source: <https://developer.themoviedb.org/reference/search-tv>
//! Source: <https://developer.themoviedb.org/reference/movie-details>
//! Source: <https://developer.themoviedb.org/reference/tv-series-details>
//! Source: <https://developer.themoviedb.org/reference/movie-release-dates>
//! Source: <https://developer.themoviedb.org/reference/tv-series-content-ratings>

use async_trait::async_trait;
use futures_util::stream::{self, StreamExt};
use reqwest::StatusCode;
use serde::Deserialize;
use std::time::Duration;

use crate::error::ProviderError;
use crate::http_client::{build_http_client, HttpClient};
use crate::pacing::RateLimiter;
use crate::traits::{MatchProvider, RateLimit};
use crate::types::{
    ProviderCastMember, ProviderCompany, ProviderContentRating, ProviderCrewMember,
    ProviderEpisode, ProviderGenre, ProviderImage, ProviderMediaType, ProviderMetadata,
    ProviderRemoteId, ProviderSearchHit, ProviderSearchResult, ProviderSeason, ProviderTrailer,
};
use mariner_types::LibraryType;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Base URL for the TMDb v3 API.
const TMDB_API_BASE: &str = "https://api.themoviedb.org/3";

/// Base URL for TMDb poster images (original size).
///
/// A `poster_path` from the API (e.g. `/pB8BM7pdSp6B6Ih7QZ4DrQ3PmJK.jpg`) is
/// appended to this prefix to form a full URL.
const TMDB_IMAGE_BASE: &str = "https://image.tmdb.org/t/p/original";

/// Prefix for movie-type provider IDs stored internally.
///
/// Example: `tmdb-movie-550` represents TMDb movie ID 550 (Fight Club).
const PROVIDER_ID_MOVIE_PREFIX: &str = "tmdb-movie-";

/// Prefix for TV-type provider IDs stored internally.
///
/// Example: `tmdb-tv-1396` represents TMDb TV series ID 1396 (Breaking Bad).
const PROVIDER_ID_TV_PREFIX: &str = "tmdb-tv-";

// ---------------------------------------------------------------------------
// TMDb response types (v3 API shapes)
// ---------------------------------------------------------------------------

/// Top-level response for `/3/search/movie` and `/3/search/tv`.
#[derive(Debug, Deserialize)]
struct TmdbSearchResponse {
    results: Vec<TmdbSearchResult>,
}

/// A single search result from either movie or TV search.
///
/// Only the fields needed for constructing a [`ProviderSearchResult`] are
/// captured; the full TMDb response has more fields, but serde silently
/// ignores unknown keys.
#[derive(Debug, Deserialize)]
struct TmdbSearchResult {
    id: i64,
    /// Movie title (present on movie results).
    #[serde(default)]
    title: Option<String>,
    /// TV show name (present on TV results).
    #[serde(default)]
    name: Option<String>,
    /// Release date (movie) or first air date (TV) — ISO 8601.
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    first_air_date: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    /// Original-language title (TMDb movie `original_title`).
    #[serde(default)]
    original_title: Option<String>,
    /// Original-language name (TMDb TV `original_name`).
    #[serde(default)]
    original_name: Option<String>,
}

/// Response for `/3/movie/{movie_id}`.
///
/// The movie `id` is known from the URL path and not captured here.
#[derive(Debug, Deserialize)]
struct TmdbMovieDetail {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    runtime: Option<i32>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: Option<i32>,
    /// TMDb attention signal, normalized into the Mariner popularity aggregate.
    #[serde(default)]
    popularity: Option<f64>,
    #[serde(default)]
    genres: Vec<TmdbGenre>,
    #[serde(default)]
    credits: Option<TmdbCredits>,
    #[serde(default)]
    tagline: Option<String>,
    #[serde(default)]
    budget: Option<i64>,
    #[serde(default)]
    revenue: Option<i64>,
    #[serde(default)]
    status: Option<String>,
    #[serde(rename = "original_language", default)]
    original_language: Option<String>,
    #[serde(rename = "origin_country", default)]
    origin_country: Vec<String>,
    #[serde(rename = "production_companies", default)]
    production_companies: Vec<TmdbCompany>,
    #[serde(rename = "external_ids", default)]
    external_ids: Option<TmdbExternalIds>,
    #[serde(default)]
    videos: Option<TmdbVideos>,
    #[serde(rename = "content_ratings", default)]
    content_ratings: Option<TmdbContentRatingsResponse>,
}

/// Response for `/3/tv/{series_id}`.
///
/// The series `id` is known from the URL path and not captured here.
#[derive(Debug, Deserialize)]
struct TmdbTvDetail {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    first_air_date: Option<String>,
    #[serde(default)]
    last_air_date: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    /// Array of episode runtimes in minutes — use the first if present.
    #[serde(default)]
    episode_run_time: Vec<i32>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: Option<i32>,
    /// TMDb attention signal, normalized into the Mariner popularity aggregate.
    #[serde(default)]
    popularity: Option<f64>,
    #[serde(default)]
    genres: Vec<TmdbGenre>,
    #[serde(default)]
    seasons: Vec<TmdbSeason>,
    #[serde(default)]
    credits: Option<TmdbCredits>,
    #[serde(default)]
    status: Option<String>,
    #[serde(rename = "original_language", default)]
    original_language: Option<String>,
    #[serde(rename = "origin_country", default)]
    origin_country: Vec<String>,
    #[serde(rename = "production_companies", default)]
    production_companies: Vec<TmdbCompany>,
    #[serde(default)]
    networks: Vec<TmdbCompany>,
    #[serde(rename = "external_ids", default)]
    external_ids: Option<TmdbExternalIds>,
    #[serde(default)]
    videos: Option<TmdbVideos>,
    #[serde(rename = "content_ratings", default)]
    content_ratings: Option<TmdbContentRatingsResponse>,
}

/// `external_ids` block from movie/tv details (via `append_to_response`).
#[derive(Debug, Deserialize)]
struct TmdbExternalIds {
    #[serde(rename = "imdb_id", default)]
    imdb_id: Option<String>,
    #[serde(rename = "tvdb_id", default)]
    tvdb_id: Option<i64>,
    #[serde(rename = "wikidata_id", default)]
    wikidata_id: Option<String>,
}

/// `videos.results[]` (via `append_to_response`) — trailers / clips / BTS.
#[derive(Debug, Deserialize)]
struct TmdbVideos {
    #[serde(default)]
    results: Vec<TmdbVideo>,
}

#[derive(Debug, Deserialize)]
struct TmdbVideo {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    site: Option<String>,
    #[serde(default)]
    r#type: Option<String>,
    #[serde(default)]
    official: Option<bool>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
}

/// Build the `images` variant list from the poster and backdrop URLs.
///
/// TMDb ships `backdrop_path` inside the very same detail payloads we already
/// fetch — capturing it costs zero extra requests. Both variants are
/// emitted when present; the poster is always the universal fallback.
fn artwork_images(poster_url: Option<&str>, backdrop_url: Option<&str>) -> Vec<ProviderImage> {
    let mut images = Vec::with_capacity(2);
    if let Some(p) = poster_url {
        images.push(ProviderImage::new(p, "poster"));
    }
    if let Some(b) = backdrop_url {
        images.push(ProviderImage::new(b, "backdrop"));
    }
    images
}

/// A production company / network.
#[derive(Debug, Deserialize)]
struct TmdbCompany {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
}

/// Response for `/3/movie/{movie_id}/release_dates`.
///
/// The US entry's `certification` (e.g. "PG-13") is used as the content rating.
/// Source: <https://developer.themoviedb.org/reference/movie-release-dates>
#[derive(Debug, Deserialize)]
struct TmdbReleaseDatesResponse {
    #[serde(default)]
    results: Vec<TmdbReleaseDatesResult>,
}

#[derive(Debug, Deserialize)]
struct TmdbReleaseDatesResult {
    #[serde(rename = "iso_3166_1", default)]
    iso_3166_1: Option<String>,
    #[serde(default)]
    release_dates: Vec<TmdbReleaseDateEntry>,
}

#[derive(Debug, Deserialize)]
struct TmdbReleaseDateEntry {
    #[serde(default)]
    certification: Option<String>,
}

/// Response for `/3/tv/{series_id}/content_ratings`.
///
/// The US entry's `rating` (e.g. "TV-MA") is used as the content rating.
/// Source: <https://developer.themoviedb.org/reference/tv-series-content-ratings>
#[derive(Debug, Deserialize)]
struct TmdbContentRatingsResponse {
    #[serde(default)]
    results: Vec<TmdbContentRatingEntry>,
}

#[derive(Debug, Deserialize)]
struct TmdbContentRatingEntry {
    #[serde(rename = "iso_3166_1", default)]
    iso_3166_1: Option<String>,
    #[serde(default)]
    rating: Option<String>,
}

/// A genre from TMDb (e.g. id=28, name="Action").
#[derive(Debug, Deserialize)]
struct TmdbGenre {
    id: i64,
    name: String,
}

/// A cast member credit from `/3/{movie|tv}/{id}/credits`.
#[derive(Debug, Deserialize)]
struct TmdbCastMember {
    id: i64,
    name: String,
    #[serde(default)]
    character: Option<String>,
    #[serde(default)]
    order: Option<i64>,
    #[serde(default)]
    profile_path: Option<String>,
}

/// A crew member credit from `/3/{movie|tv}/{id}/credits`.
#[derive(Debug, Deserialize)]
struct TmdbCrewMember {
    id: i64,
    name: String,
    job: String,
    #[serde(default)]
    profile_path: Option<String>,
}

/// Top-level response for `/3/{movie|tv}/{id}/credits` (nested via `append_to_response`).
#[derive(Debug, Deserialize)]
struct TmdbCredits {
    #[serde(default)]
    cast: Vec<TmdbCastMember>,
    #[serde(default)]
    crew: Vec<TmdbCrewMember>,
}

/// A person from `GET /person/{id}`.
///
/// TMDb's own person id is a stable bridge within TMDb, but the cross-provider
/// IMDb bridge lives on this record's `imdb_id` field (e.g. "tt0000111").
#[derive(Debug, Deserialize)]
struct TmdbPersonDetail {
    #[serde(rename = "imdb_id", default)]
    imdb_id: Option<String>,
}

/// A TV season from `/3/tv/{id}` (seasons array in the series details response).
#[derive(Debug, Deserialize)]
struct TmdbSeason {
    season_number: i64,
    #[serde(default)]
    episode_count: Option<i64>,
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    air_date: Option<String>,
}

/// A TV episode from `/3/tv/{id}/season/{n}` (`episodes[]`).
///
/// TMDb has NO single-call endpoint that returns every episode of a series
/// (`append_to_response=episodes` is silently ignored), so the per-episode
/// harvest requires a per-season detail request. Source:
/// <https://developer.themoviedb.org/reference/tv-season-details>
#[derive(Debug, Deserialize)]
struct TmdbEpisode {
    id: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(rename = "air_date", default)]
    air_date: Option<String>,
    #[serde(rename = "still_path", default)]
    still_path: Option<String>,
    #[serde(rename = "episode_number")]
    episode_number: i64,
    /// This season's number (also on the parent detail; present per episode too).
    #[serde(rename = "season_number", default)]
    season_number: Option<i64>,
    #[serde(default)]
    runtime: Option<i32>,
    #[serde(rename = "vote_average", default)]
    vote_average: Option<f64>,
    #[serde(rename = "vote_count", default)]
    vote_count: Option<i32>,
    #[serde(rename = "episode_type", default)]
    episode_type: Option<String>,
    #[serde(rename = "production_code", default)]
    production_code: Option<String>,
}

/// Top-level response for `/3/tv/{id}/season/{n}`. Only the pieces needed to
/// populate [`ProviderSeason::episodes`] and [`ProviderSeason::trailers`] are
/// captured (the season number itself comes from the series `seasons[]` array).
#[derive(Debug, Deserialize)]
struct TmdbSeasonDetail {
    #[serde(default)]
    episodes: Vec<TmdbEpisode>,
    /// `append_to_response=videos` — season-level trailers/clips.
    #[serde(default)]
    videos: Option<TmdbVideos>,
}

/// TMDb error response body.
#[derive(Debug, Deserialize)]
struct TmdbErrorResponse {
    #[serde(default)]
    status_code: Option<i32>,
    #[serde(default)]
    status_message: Option<String>,
}

// ---------------------------------------------------------------------------
// TmdbProvider
// ---------------------------------------------------------------------------

/// A metadata provider that queries The Movie Database (TMDb) v3 API.
///
/// # Example
///
/// ```rust,ignore
/// use mariner_providers::tmdb::TmdbProvider;
///
/// let provider = TmdbProvider::new("your_access_token".into());
/// ```
pub struct TmdbProvider {
    /// Reusable HTTP client with timeouts and connection pooling.
    client: HttpClient,
    /// TMDb API Read Access Token (Bearer token). Not the v3 `api_key`.
    access_token: String,
    /// Base URL for API requests. Defaults to `https://api.themoviedb.org/3`.
    /// Overridable in tests via `with_mock_base`.
    base_url: String,
    /// Language tag for metadata (BCP 47, e.g. "en-US", "fr-FR").
    /// Passed as the `language` query parameter to TMDb API calls.
    language: String,
    /// Per-process person-id → remote-ids cache. The IMDb bridge lives on a
    /// dedicated `GET /person/{id}` call per distinct cast/crew member, and a
    /// franchise's shared cast would otherwise be re-fetched for every enriched
    /// item. Successes only — a failed fetch is retried next time (lenient).
    person_ids_cache: std::sync::Mutex<std::collections::HashMap<i64, Vec<ProviderRemoteId>>>,
    /// Shared per-provider pacer for the `person/{id}` harvest fan-out. The
    /// gateway already paces search + details calls, but the person harvest
    /// runs inside `people_remote_ids` with N enrichment workers × `FANOUT`
    /// concurrent unpaced calls — which used to burst past TMDb's ~40 req/s
    /// soft ceiling into 429s (Issue 5b).
    pacer: std::sync::Arc<RateLimiter>,
}

/// Configuration for constructing a [`TmdbProvider`] pointed at a mock server.
///
/// Only available in test builds.
#[cfg(test)]
pub struct MockBaseConfig {
    pub access_token: String,
    pub client: HttpClient,
    pub base_url: String,
    pub language: String,
}

/// Build the provider-id registry keys from a TMDb `external_ids` block.
/// The IMDb id is the cross-provider bridge (used by TVDb too); TMDb's own
/// `tvdb_id` proves the direct TVDb↔TMDb link for shows; wikidata is a bonus.
fn remote_ids_from_external(e: &TmdbExternalIds) -> Vec<ProviderRemoteId> {
    let mut ids = Vec::new();
    if let Some(imdb) = &e.imdb_id {
        ids.push(ProviderRemoteId {
            source: "imdb".to_owned(),
            id: imdb.clone(),
        });
    }
    if let Some(tvdb) = e.tvdb_id {
        ids.push(ProviderRemoteId {
            source: "tvdb".to_owned(),
            id: tvdb.to_string(),
        });
    }
    if let Some(wikidata) = &e.wikidata_id {
        ids.push(ProviderRemoteId {
            source: "wikidata".to_owned(),
            id: wikidata.clone(),
        });
    }
    ids
}

/// Resolve a TMDb video `key`+`site` into a watchable URL (YouTube / Vimeo)
/// so trailers survive the multi-value `videos.results[]` array.
fn video_url(site: Option<&str>, key: &str) -> String {
    match site {
        Some("Vimeo") => format!("https://vimeo.com/{key}"),
        _ => format!("https://www.youtube.com/watch?v={key}"),
    }
}

/// Map a TMDb video object to a [`ProviderTrailer`], keeping the `site` and
/// `published_at` the API returns (both have dedicated storage columns).
fn trailer_from_video(vid: &TmdbVideo) -> Option<ProviderTrailer> {
    let key = vid.key.as_ref()?;
    Some(ProviderTrailer {
        name: vid.name.clone(),
        url: Some(video_url(vid.site.as_deref(), key)),
        language: None,
        runtime: None,
        kind: vid.r#type.clone(),
        is_official: vid.official,
        provider_id: vid.id.clone(),
        site: vid.site.clone(),
        published_at: mariner_types::iso_date_to_epoch(vid.published_at.as_deref()),
    })
}

impl TmdbProvider {
    /// TMDb's documented rate limit — shared by the gateway-facing
    /// [`rate_limit`](Self::rate_limit) and the provider's own person-harvest
    /// pacer so they can never drift apart.
    fn rate_limit_config() -> RateLimit {
        RateLimit {
            requests: 40,
            window: Duration::from_secs(1),
            source: "TMDb docs § Rate Limiting — ~40 req/s soft ceiling",
        }
    }

    /// Create a provider pointed at the live TMDb API.
    ///
    /// The `access_token` is a TMDb API Read Access Token (v4 auth), not a
    /// legacy v3 `api_key`.
    ///
    /// `language` is a BCP 47 language tag (e.g. "en-US", "fr-FR").
    /// Pass `None` for the default ("en-US").
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ProviderFailure`] if the HTTP client cannot
    /// be initialised (e.g. TLS backend failure).
    pub fn new(access_token: String, language: Option<String>) -> Result<Self, ProviderError> {
        let client = build_http_client()?;
        Ok(Self {
            client,
            access_token,
            base_url: TMDB_API_BASE.to_string(),
            language: language.unwrap_or_else(|| "en-US".to_string()),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            pacer: std::sync::Arc::new(RateLimiter::new(&Self::rate_limit_config())),
        })
    }

    /// Create a provider with a custom HTTP client.
    ///
    /// Useful when the caller manages its own client pool or wants custom
    /// timeouts / TLS settings.
    pub fn with_client(access_token: String, client: HttpClient, language: Option<String>) -> Self {
        Self {
            client,
            access_token,
            base_url: TMDB_API_BASE.to_string(),
            language: language.unwrap_or_else(|| "en-US".to_string()),
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            pacer: std::sync::Arc::new(RateLimiter::new(&Self::rate_limit_config())),
        }
    }

    /// Create a provider pointed at a mock server (test-only).
    ///
    /// The `base_url` should include the mock server's URI *plus* `/3` so that
    /// `api_url(\"search/movie\")` produces e.g. `http://127.0.0.1:12345/3/search/movie`.
    #[cfg(test)]
    pub fn with_mock_base(config: MockBaseConfig) -> Self {
        Self {
            client: config.client,
            access_token: config.access_token,
            base_url: config.base_url,
            language: config.language,
            person_ids_cache: std::sync::Mutex::new(std::collections::HashMap::new()),
            pacer: std::sync::Arc::new(RateLimiter::new(&Self::rate_limit_config())),
        }
    }

    /// Return the effective API base URL.
    fn api_base(&self) -> &str {
        // During tests, a MockBaseConfig may have been used with an empty base_url;
        // fall back to the real TMDb URL in that edge case.
        if self.base_url.is_empty() {
            TMDB_API_BASE
        } else {
            &self.base_url
        }
    }

    fn api_url(&self, path: &str) -> String {
        format!("{}/{}", self.api_base(), path)
    }

    fn auth_header(&self) -> String {
        format!("Bearer {}", self.access_token)
    }

    /// Build a full poster URL from a `poster_path`.
    ///
    /// If the path is `None` or empty, returns `None`. Otherwise prepends
    /// `TMDB_IMAGE_BASE`.
    fn poster_url(path: Option<&str>) -> Option<String> {
        let p = path?;
        if p.is_empty() {
            None
        } else {
            Some(format!("{TMDB_IMAGE_BASE}{p}"))
        }
    }

    /// Search returns the provider's own search payload, including the
    /// synopsis/poster fields TMDb already ships on search results. Shared by
    /// the plain search and the request explorer's richer search.
    async fn search_hits(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchHit>, ProviderError> {
        let (endpoint, provider_media_type, prefix) = match media_type {
            LibraryType::Movie => (
                "search/movie",
                ProviderMediaType::Movie,
                PROVIDER_ID_MOVIE_PREFIX,
            ),
            LibraryType::Tv => ("search/tv", ProviderMediaType::Tv, PROVIDER_ID_TV_PREFIX),
            other => {
                return Err(ProviderError::ProviderFailure(format!(
                    "TMDb search does not support media type: {other:?}"
                )))
            }
        };

        let body: TmdbSearchResponse = self.get_json(endpoint, &[("query", query)]).await?;

        let hits: Vec<ProviderSearchHit> = body
            .results
            .into_iter()
            .map(|r| {
                let title = r.title.or(r.name).unwrap_or_default();
                let year = r
                    .release_date
                    .or(r.first_air_date)
                    .as_ref()
                    .and_then(|d| d.split('-').next())
                    .and_then(|y| y.parse::<i64>().ok());
                let mut alternate_titles = Vec::new();
                if let Some(original) = r.original_title.or(r.original_name) {
                    if !original.trim().is_empty() && !original.eq_ignore_ascii_case(&title) {
                        alternate_titles.push(original);
                    }
                }

                ProviderSearchHit {
                    result: ProviderSearchResult {
                        provider_id: format!("{prefix}{}", r.id),
                        title,
                        year,
                        media_type: provider_media_type.clone(),
                    },
                    overview: r.overview.filter(|value| !value.trim().is_empty()),
                    poster_url: Self::poster_url(r.poster_path.as_deref()),
                    alternate_titles,
                }
            })
            .collect();

        if hits.is_empty() {
            // Match the stub provider's contract: zero results = NotFound,
            // so callers don't need to know which concrete provider they're
            // talking to just to handle "nothing matched."
            return Err(ProviderError::NotFound(query.to_string()));
        }

        Ok(hits)
    }

    /// One-call display summary for request submission. Never asks for
    /// credits, videos, external ids, release dates, or images — the request
    /// stores only the display fields and must not wait on the enrichment
    /// workload.
    async fn fetch_summary_internal(
        &self,
        provider_id: &str,
    ) -> Result<ProviderMetadata, ProviderError> {
        let lang = self.language.as_str();
        if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_MOVIE_PREFIX) {
            let detail: TmdbMovieDetail = self
                .get_json(&format!("movie/{id_str}"), &[("language", lang)])
                .await
                .map_err(|e| match e {
                    ProviderError::NotFound(_) => ProviderError::NotFound(provider_id.to_string()),
                    other => other,
                })?;
            let year = detail
                .release_date
                .as_ref()
                .and_then(|d| d.split('-').next())
                .and_then(|y| y.parse::<i64>().ok());
            Ok(ProviderMetadata {
                provider_id: provider_id.to_string(),
                title: detail.title.unwrap_or_default(),
                year,
                media_type: ProviderMediaType::Movie,
                runtime: detail.runtime.map(|r| r as i64),
                overview: detail.overview,
                poster_url: Self::poster_url(detail.poster_path.as_deref()),
                provider: "tmdb".to_string(),
                release_date: detail.release_date,
                vote_average: detail.vote_average,
                vote_count: detail.vote_count.map(|v| v as i64),
                ..Default::default()
            })
        } else if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_TV_PREFIX) {
            let detail: TmdbTvDetail = self
                .get_json(&format!("tv/{id_str}"), &[("language", lang)])
                .await
                .map_err(|e| match e {
                    ProviderError::NotFound(_) => ProviderError::NotFound(provider_id.to_string()),
                    other => other,
                })?;
            let year = detail
                .first_air_date
                .as_ref()
                .and_then(|d| d.split('-').next())
                .and_then(|y| y.parse::<i64>().ok());
            Ok(ProviderMetadata {
                provider_id: provider_id.to_string(),
                title: detail.name.unwrap_or_default(),
                year,
                media_type: ProviderMediaType::Tv,
                runtime: detail.episode_run_time.first().map(|r| *r as i64),
                overview: detail.overview,
                poster_url: Self::poster_url(detail.poster_path.as_deref()),
                provider: "tmdb".to_string(),
                release_date: detail.first_air_date,
                vote_average: detail.vote_average,
                vote_count: detail.vote_count.map(|v| v as i64),
                ..Default::default()
            })
        } else {
            Err(ProviderError::NotFound(provider_id.to_string()))
        }
    }

    /// Pick the best content rating from a list of release-date results.
    ///
    /// Prefers the US certification; falls back to the first non-empty
    /// certification from any country.
    fn pick_certification(results: &[TmdbReleaseDatesResult]) -> Option<String> {
        // First pass: look for a US entry with a non-empty certification.
        for entry in results {
            if entry.iso_3166_1.as_deref() == Some("US") {
                for rd in &entry.release_dates {
                    if let Some(ref cert) = rd.certification {
                        if !cert.is_empty() {
                            return Some(cert.clone());
                        }
                    }
                }
            }
        }
        // Fallback: any entry with a non-empty certification.
        for entry in results {
            for rd in &entry.release_dates {
                if let Some(ref cert) = rd.certification {
                    if !cert.is_empty() {
                        return Some(cert.clone());
                    }
                }
            }
        }
        None
    }

    /// Pick the best TV content rating from a list of content-rating results.
    ///
    /// Same strategy as [`pick_certification`] — US preferred, fallback to any.
    fn pick_tv_rating(results: &[TmdbContentRatingEntry]) -> Option<String> {
        // First pass: look for a US entry with a non-empty rating.
        for entry in results {
            if entry.iso_3166_1.as_deref() == Some("US") {
                if let Some(ref rating) = entry.rating {
                    if !rating.is_empty() {
                        return Some(rating.clone());
                    }
                }
            }
        }
        // Fallback: any entry with a non-empty rating.
        for entry in results {
            if let Some(ref rating) = entry.rating {
                if !rating.is_empty() {
                    return Some(rating.clone());
                }
            }
        }
        None
    }

    /// Fetch the movie's content rating from the release-dates endpoint.
    ///
    /// Lenient: any failure yields `None` — a missing/errored release-dates
    /// response must not fail the whole details fetch.
    async fn fetch_movie_content_rating(&self, rating_path: &str) -> Option<String> {
        let body: TmdbReleaseDatesResponse = self.get_json(rating_path, &[]).await.ok()?;
        Self::pick_certification(&body.results)
    }

    /// Fetch the series' content rating from the content-ratings endpoint.
    ///
    /// Lenient: any failure yields `None` — a missing/errored content-ratings
    /// response must not fail the whole details fetch.
    async fn fetch_tv_content_rating(&self, content_ratings_path: &str) -> Option<String> {
        let body: TmdbContentRatingsResponse =
            self.get_json(content_ratings_path, &[]).await.ok()?;
        Self::pick_tv_rating(&body.results)
    }

    /// Startup credential probe — one authenticated request so a bad read
    /// access token is caught at boot (Issue 1), not on the first enrichment
    /// run. `InvalidCredentials` → the service builder disables the provider;
    /// transient failures keep it (requests retry naturally).
    pub async fn validate_credentials(&self) -> Result<(), ProviderError> {
        self.get_json::<serde_json::Value>("configuration", &[])
            .await
            .map(|_| ())
    }

    /// Send a GET request to TMDb, check for known error status codes, and
    /// deserialize the response body.
    ///
    /// Transient 429s (shared ~40 req/s soft ceiling) are retried up to 3
    /// attempts (2 retries) with a short linear backoff before surfacing
    /// [`ProviderError::RateLimited`] — a single burst from another consumer
    /// must not fail the whole item.
    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ProviderError> {
        let url = self.api_url(path);

        // The request must be re-built per attempt — the reqwest builder (and
        // the response body) is consumed by `send`.
        let mut attempts = 0u32;
        loop {
            attempts += 1;
            let response = self
                .client
                .get(&url)
                .header("Authorization", self.auth_header())
                .query(query)
                .send()
                .await
                .map_err(|e| ProviderError::ProviderFailure(format!("HTTP request failed: {e}")))?;

            let status = response.status();

            if status == StatusCode::TOO_MANY_REQUESTS {
                if attempts < 3 {
                    tokio::time::sleep(Duration::from_millis(250 * attempts as u64)).await;
                    continue;
                }
                return Err(ProviderError::RateLimited(
                    "TMDb rate limit exceeded".to_string(),
                ));
            }

            if status == StatusCode::UNAUTHORIZED {
                // Try to parse the error body for a better message; fall back to
                // a sensible default if parsing fails.
                let body: TmdbErrorResponse = response.json().await.unwrap_or(TmdbErrorResponse {
                    status_code: Some(7),
                    status_message: Some("Invalid API key".into()),
                });
                return Err(ProviderError::InvalidCredentials(format!(
                    "TMDb authentication failed (status={}): {}",
                    body.status_code.unwrap_or(7),
                    body.status_message.as_deref().unwrap_or("unknown error")
                )));
            }

            if status == StatusCode::NOT_FOUND {
                // For search, the caller-visible message is the query string.
                // For details, the provider_id is embedded in the URL path, but
                // the caller passes it — we don't have it here. The caller
                // handles the NotFound message wrapping.
                return Err(ProviderError::NotFound(format!(
                    "TMDb returned 404 for {path}"
                )));
            }

            if !status.is_success() {
                return Err(ProviderError::ProviderFailure(format!(
                    "TMDb returned HTTP {status}"
                )));
            }

            return response.json().await.map_err(|e| {
                ProviderError::ProviderFailure(format!("failed to parse TMDb response: {e}"))
            });
        }
    }

    /// Harvest the cross-provider `remote_ids` (the IMDb id) for each distinct
    /// person id seen in a credits block.
    ///
    /// TMDb credits only carry TMDb's own person `id`; the IMDb bridge lives on
    /// `GET /person/{id}`. The distinct ids are fetched **concurrently** with a
    /// small bounded fan-out — a 30–60-person cast makes the IMDb harvest the
    /// dominant per-item cost, and a serial loop cost every movie/show N
    /// sequential round trips (a 40-person cast at ~300ms per call ≈ 12s per
    /// item, which throttled whole-library enrichment to ~1 item/s). The bound
    /// stays well under TMDb's ~40 req/s soft ceiling; failures are lenient.
    /// Results are cached per person so a franchise's shared cast is fetched
    /// once per process, not once per enriched item; on any error the person
    /// simply yields no `remote_ids` rather than failing the whole fetch.
    async fn people_remote_ids(
        &self,
        person_ids: impl IntoIterator<Item = i64>,
        language: &str,
    ) -> std::collections::HashMap<i64, Vec<ProviderRemoteId>> {
        /// Cap on concurrent `person/{id}` fetches per harvest call — polite
        /// to TMDb (soft ceiling ~40 req/s) while still parallelizing the
        /// dominant per-item latency.
        const FANOUT: usize = 8;

        let mut ids_by_person: std::collections::HashMap<i64, Vec<ProviderRemoteId>> =
            std::collections::HashMap::new();
        let mut uncached: Vec<i64> = Vec::new();
        for id in person_ids {
            // Cache hit: reuse the harvested ids (or the empty-ids entry) and
            // skip the HTTP call entirely.
            if let Some(cached) = self
                .person_ids_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .cloned()
            {
                ids_by_person.insert(id, cached);
            } else if !uncached.contains(&id) {
                uncached.push(id);
            }
        }
        if uncached.is_empty() {
            return ids_by_person;
        }

        let lang = language.to_owned();
        let fetched: Vec<(i64, Result<TmdbPersonDetail, ProviderError>)> =
            stream::iter(uncached.iter().copied())
                .map(|id| {
                    let lang = lang.clone();
                    async move {
                        // Pace the person harvest on the provider's own limiter —
                        // the gateway's pacer only covers search + details calls,
                        // so N workers × FANOUT would otherwise burst past TMDb's
                        // soft ceiling into 429s (Issue 5b).
                        self.pacer.acquire().await;
                        let detail = self
                            .get_json::<TmdbPersonDetail>(
                                &format!("person/{id}"),
                                &[("language", lang.as_str())],
                            )
                            .await;
                        (id, detail)
                    }
                })
                .buffer_unordered(FANOUT)
                .collect()
                .await;

        for (id, detail) in fetched {
            let ids = detail
                .ok()
                .and_then(|d| {
                    d.imdb_id.map(|imdb_id| {
                        vec![ProviderRemoteId {
                            source: "imdb".to_owned(),
                            id: imdb_id,
                        }]
                    })
                })
                .unwrap_or_default();
            self.person_ids_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, ids.clone());
            ids_by_person.insert(id, ids);
        }
        ids_by_person
    }
}

// ---------------------------------------------------------------------------
// Trait implementation
// ---------------------------------------------------------------------------

#[async_trait]
impl MatchProvider for TmdbProvider {
    fn name(&self) -> &'static str {
        "tmdb"
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        Some(Self::rate_limit_config())
    }

    async fn search(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        Ok(self
            .search_hits(query, media_type)
            .await?
            .into_iter()
            .map(|hit| hit.result)
            .collect())
    }

    async fn search_with_details(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchHit>, ProviderError> {
        self.search_hits(query, media_type).await
    }

    async fn fetch_summary(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        self.fetch_summary_internal(provider_id).await
    }

    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        let (tmdb_id, media_type) =
            if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_MOVIE_PREFIX) {
                (id_str, ProviderMediaType::Movie)
            } else if let Some(id_str) = provider_id.strip_prefix(PROVIDER_ID_TV_PREFIX) {
                (id_str, ProviderMediaType::Tv)
            } else {
                return Err(ProviderError::NotFound(provider_id.to_string()));
            };

        match media_type {
            ProviderMediaType::Movie => {
                // Fire the details and release-dates requests concurrently — the
                // rating call only needs the TMDb ID, not the details response.
                // `append_to_response=credits` nests cast + crew in the response.
                let details_path = format!("movie/{tmdb_id}");
                let rating_path = format!("movie/{tmdb_id}/release_dates");
                let lang = self.language.as_str();
                let movie_params = &[
                    ("language", lang),
                    (
                        "append_to_response",
                        "credits,external_ids,videos,content_ratings",
                    ),
                ];
                let (detail, content_rating): (
                    Result<TmdbMovieDetail, ProviderError>,
                    Option<String>,
                ) = tokio::join!(
                    self.get_json(&details_path, movie_params),
                    self.fetch_movie_content_rating(&rating_path),
                );

                let detail = detail.map_err(|e| match e {
                    ProviderError::NotFound(_) => ProviderError::NotFound(provider_id.to_string()),
                    other => other,
                })?;

                let year = detail
                    .release_date
                    .as_ref()
                    .and_then(|d| d.split('-').next())
                    .and_then(|y| y.parse::<i64>().ok());

                let genres: Vec<ProviderGenre> = detail
                    .genres
                    .into_iter()
                    .map(|g| ProviderGenre {
                        provider_id: Some(g.id.to_string()),
                        name: g.name,
                        remote_ids: vec![],
                    })
                    .collect();

                let (cast, crew) = if let Some(credits) = detail.credits {
                    // Collect every distinct TMDb person id across cast + crew so
                    // the lenient per-person IMDb harvest is fetched once each.
                    let person_ids: std::collections::HashSet<i64> = credits
                        .cast
                        .iter()
                        .map(|c| c.id)
                        .chain(credits.crew.iter().map(|c| c.id))
                        .collect();
                    let people_remote_ids = self.people_remote_ids(person_ids, lang).await;

                    let cast: Vec<ProviderCastMember> = credits
                        .cast
                        .into_iter()
                        .map(|c| ProviderCastMember {
                            provider_id: Some(c.id.to_string()),
                            name: c.name,
                            character: c.character,
                            order: c.order,
                            image_url: c.profile_path.map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
                            remote_ids: people_remote_ids.get(&c.id).cloned().unwrap_or_default(),
                        })
                        .collect();
                    let crew: Vec<ProviderCrewMember> = credits
                        .crew
                        .into_iter()
                        .map(|c| ProviderCrewMember {
                            provider_id: Some(c.id.to_string()),
                            name: c.name,
                            job: c.job,
                            image_url: c.profile_path.map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
                            remote_ids: people_remote_ids.get(&c.id).cloned().unwrap_or_default(),
                        })
                        .collect();
                    (cast, crew)
                } else {
                    (vec![], vec![])
                };

                let remote_ids: Vec<ProviderRemoteId> = detail
                    .external_ids
                    .as_ref()
                    .map(remote_ids_from_external)
                    .unwrap_or_default();

                let companies: Vec<ProviderCompany> = detail
                    .production_companies
                    .iter()
                    .filter_map(|c| {
                        c.name.as_ref().map(|name| ProviderCompany {
                            name: name.clone(),
                            provider_id: c.id.map(|id| id.to_string()),
                            slug: None,
                        })
                    })
                    .collect();

                let content_ratings: Vec<ProviderContentRating> = match &detail.content_ratings {
                    Some(resp) if !resp.results.is_empty() => resp
                        .results
                        .iter()
                        .filter_map(|r| {
                            r.rating.clone().map(|rating| ProviderContentRating {
                                rating,
                                country: r.iso_3166_1.clone(),
                            })
                        })
                        .collect(),
                    _ => content_rating
                        .clone()
                        .into_iter()
                        .map(|rating| ProviderContentRating {
                            rating,
                            country: Some("US".to_owned()),
                        })
                        .collect(),
                };

                let trailers: Vec<ProviderTrailer> = detail
                    .videos
                    .as_ref()
                    .map(|v| v.results.iter().filter_map(trailer_from_video).collect())
                    .unwrap_or_default();

                let poster_url = Self::poster_url(detail.poster_path.as_deref());
                let backdrop_url = Self::poster_url(detail.backdrop_path.as_deref());
                let images = artwork_images(poster_url.as_deref(), backdrop_url.as_deref());

                Ok(ProviderMetadata {
                    provider_id: provider_id.to_string(),
                    title: detail.title.unwrap_or_default(),
                    year,
                    media_type: ProviderMediaType::Movie,
                    runtime: detail.runtime.map(|r| r as i64),
                    overview: detail.overview,
                    poster_url,
                    provider: "tmdb".to_string(),
                    release_date: detail.release_date,
                    vote_average: detail.vote_average,
                    vote_count: detail.vote_count.map(|c| c as i64),
                    score: detail.popularity,
                    content_rating,
                    genres,
                    cast,
                    crew,
                    seasons: vec![],
                    artist_credits: vec![],
                    remote_ids,
                    companies,
                    content_ratings,
                    status: detail.status,
                    original_language: detail.original_language,
                    original_country: detail.origin_country.first().cloned(),
                    tagline: detail.tagline,
                    budget: detail.budget,
                    revenue: detail.revenue,
                    trailers,
                    images,
                    ..Default::default()
                })
            }
            ProviderMediaType::Tv => {
                // Fire the details and content-ratings requests concurrently —
                // same reasoning as the movie branch above.
                // `append_to_response=credits` nests cast + crew in the response.
                let details_path = format!("tv/{tmdb_id}");
                let rating_path = format!("tv/{tmdb_id}/content_ratings");
                let lang = self.language.as_str();
                let tv_params = &[
                    ("language", lang),
                    (
                        "append_to_response",
                        "credits,external_ids,videos,content_ratings",
                    ),
                ];
                let (detail, content_rating): (
                    Result<TmdbTvDetail, ProviderError>,
                    Option<String>,
                ) = tokio::join!(
                    self.get_json(&details_path, tv_params),
                    self.fetch_tv_content_rating(&rating_path),
                );

                let detail = detail.map_err(|e| match e {
                    ProviderError::NotFound(_) => ProviderError::NotFound(provider_id.to_string()),
                    other => other,
                })?;

                let year = detail
                    .first_air_date
                    .as_ref()
                    .and_then(|d| d.split('-').next())
                    .and_then(|y| y.parse::<i64>().ok());

                // Use the first episode runtime if available.
                let runtime = detail.episode_run_time.first().copied().map(|r| r as i64);

                let genres: Vec<ProviderGenre> = detail
                    .genres
                    .into_iter()
                    .map(|g| ProviderGenre {
                        provider_id: Some(g.id.to_string()),
                        name: g.name,
                        remote_ids: vec![],
                    })
                    .collect();

                let seasons: Vec<ProviderSeason> = {
                    let mut seasons: Vec<ProviderSeason> = Vec::new();
                    for s in detail.seasons {
                        // Skip the "Specials" season (0) for episode backfill,
                        // matching the TVDb mapper — but keep the season's own
                        // metadata surfaced in the list.
                        let mut provider_season = ProviderSeason {
                            season_number: s.season_number,
                            episode_count: s.episode_count,
                            provider_id: Some(s.id.to_string()),
                            name: s.name,
                            poster_url: Self::poster_url(s.poster_path.as_deref()),
                            overview: s.overview,
                            air_date: s.air_date,
                            ..Default::default()
                        };
                        if s.season_number != 0 {
                            // TMDb has NO all-episodes endpoint (D9): one
                            // `tv/{id}/season/{n}` call per season, serial
                            // within the gateway-paced details fetch. Failures
                            // are WARNed so an episode-less season is
                            // distinguishable from a failed one (the D9
                            // rate-tier gate is a documented deferral —
                            // ).
                            let path = format!("tv/{tmdb_id}/season/{}", s.season_number);
                            match self
                                .get_json::<TmdbSeasonDetail>(
                                    &path,
                                    &[("language", lang), ("append_to_response", "videos")],
                                )
                                .await
                            {
                                Ok(season_detail) => {
                                    provider_season.episodes = season_detail
                                        .episodes
                                        .into_iter()
                                        .map(|e| ProviderEpisode {
                                            season_number: e
                                                .season_number
                                                .unwrap_or(s.season_number),
                                            episode_number: e.episode_number,
                                            name: e.name,
                                            overview: e.overview,
                                            air_date: e.air_date,
                                            still_url: e
                                                .still_path
                                                .map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
                                            runtime: e.runtime.map(|r| r as i64),
                                            vote_average: e.vote_average,
                                            vote_count: e.vote_count.map(|c| c as i64),
                                            provider_id: Some(e.id.to_string()),
                                            episode_type: e.episode_type,
                                            production_code: e.production_code,
                                            ..Default::default()
                                        })
                                        .collect();
                                    // Season-level trailers/videos (same shape as the
                                    // show/movie `videos` harvesting).
                                    provider_season.trailers = season_detail
                                        .videos
                                        .as_ref()
                                        .map(|v| {
                                            v.results
                                                .iter()
                                                .filter_map(trailer_from_video)
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                }
                                Err(e) => {
                                    tracing::warn!(
                                        season = s.season_number,
                                        error = %e,
                                        "tmdb: per-season episode fetch failed — season kept without episodes"
                                    );
                                }
                            }
                        }
                        seasons.push(provider_season);
                    }
                    seasons
                };

                let (cast, crew) = if let Some(credits) = detail.credits {
                    // Collect every distinct TMDb person id across cast + crew so
                    // the lenient per-person IMDb harvest is fetched once each.
                    let person_ids: std::collections::HashSet<i64> = credits
                        .cast
                        .iter()
                        .map(|c| c.id)
                        .chain(credits.crew.iter().map(|c| c.id))
                        .collect();
                    let people_remote_ids = self.people_remote_ids(person_ids, lang).await;

                    let cast: Vec<ProviderCastMember> = credits
                        .cast
                        .into_iter()
                        .map(|c| ProviderCastMember {
                            provider_id: Some(c.id.to_string()),
                            name: c.name,
                            character: c.character,
                            order: c.order,
                            image_url: c.profile_path.map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
                            remote_ids: people_remote_ids.get(&c.id).cloned().unwrap_or_default(),
                        })
                        .collect();
                    let crew: Vec<ProviderCrewMember> = credits
                        .crew
                        .into_iter()
                        .map(|c| ProviderCrewMember {
                            provider_id: Some(c.id.to_string()),
                            name: c.name,
                            job: c.job,
                            image_url: c.profile_path.map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
                            remote_ids: people_remote_ids.get(&c.id).cloned().unwrap_or_default(),
                        })
                        .collect();
                    (cast, crew)
                } else {
                    (vec![], vec![])
                };

                let remote_ids: Vec<ProviderRemoteId> = detail
                    .external_ids
                    .as_ref()
                    .map(remote_ids_from_external)
                    .unwrap_or_default();

                let companies: Vec<ProviderCompany> = detail
                    .production_companies
                    .iter()
                    .filter_map(|c| {
                        c.name.as_ref().map(|name| ProviderCompany {
                            name: name.clone(),
                            provider_id: c.id.map(|id| id.to_string()),
                            slug: None,
                        })
                    })
                    .collect();

                let networks: Vec<ProviderCompany> = detail
                    .networks
                    .iter()
                    .filter_map(|n| {
                        n.name.as_ref().map(|name| ProviderCompany {
                            name: name.clone(),
                            provider_id: n.id.map(|id| id.to_string()),
                            slug: None,
                        })
                    })
                    .collect();

                let content_ratings: Vec<ProviderContentRating> = match &detail.content_ratings {
                    Some(resp) if !resp.results.is_empty() => resp
                        .results
                        .iter()
                        .filter_map(|r| {
                            r.rating.clone().map(|rating| ProviderContentRating {
                                rating,
                                country: r.iso_3166_1.clone(),
                            })
                        })
                        .collect(),
                    _ => content_rating
                        .clone()
                        .into_iter()
                        .map(|rating| ProviderContentRating {
                            rating,
                            country: Some("US".to_owned()),
                        })
                        .collect(),
                };

                let trailers: Vec<ProviderTrailer> = detail
                    .videos
                    .as_ref()
                    .map(|v| v.results.iter().filter_map(trailer_from_video).collect())
                    .unwrap_or_default();

                let poster_url = Self::poster_url(detail.poster_path.as_deref());
                let backdrop_url = Self::poster_url(detail.backdrop_path.as_deref());
                let images = artwork_images(poster_url.as_deref(), backdrop_url.as_deref());

                Ok(ProviderMetadata {
                    provider_id: provider_id.to_string(),
                    title: detail.name.unwrap_or_default(),
                    year,
                    media_type: ProviderMediaType::Tv,
                    runtime,
                    overview: detail.overview,
                    poster_url,
                    provider: "tmdb".to_string(),
                    release_date: detail.first_air_date.as_deref().map(str::to_owned),
                    vote_average: detail.vote_average,
                    vote_count: detail.vote_count.map(|c| c as i64),
                    score: detail.popularity,
                    content_rating,
                    genres,
                    cast,
                    crew,
                    seasons,
                    artist_credits: vec![],
                    remote_ids,
                    companies,
                    content_ratings,
                    networks,
                    status: detail.status,
                    original_language: detail.original_language,
                    original_country: detail.origin_country.first().cloned(),
                    first_aired: detail.first_air_date,
                    last_aired: detail.last_air_date,
                    average_runtime: detail.episode_run_time.first().copied().map(|r| r as i64),
                    trailers,
                    images,
                    ..Default::default()
                })
            }
            // Safety net — unreachable in practice (provider_id prefix parsing
            // only yields Movie or Tv), but kept as an explicit error rather
            // than a panic in case a future refactor introduces a new variant.
            _ => Err(ProviderError::ProviderFailure(
                "unsupported media type for TMDb details".into(),
            )),
        }
    }

    fn canonical_provider_id(&self, id: &str, library_type: &LibraryType) -> String {
        // A scoped id is unambiguous regardless of library type — pass it through.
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    // -- canned fixtures ----------------------------------------------------

    fn inception_search_body() -> serde_json::Value {
        serde_json::json!({
            "page": 1,
            "results": [{
                "adult": false,
                "backdrop_path": "/8ZTVqvKDQ8emSGUEMjsS4yHAwrp.jpg",
                "genre_ids": [28, 878, 12],
                "id": 27205,
                "original_language": "en",
                "original_title": "Inception",
                "overview": "Cobb, a skilled thief who commits corporate espionage by infiltrating the subconscious of his targets is offered a chance to regain his old life.",
                "popularity": 85.312,
                "poster_path": "/oYuLEt3zVCKq57qu2F8dT7NIa6f.jpg",
                "release_date": "2010-07-15",
                "title": "Inception",
                "video": false,
                "vote_average": 8.4,
                "vote_count": 35947
            }],
            "total_pages": 1,
            "total_results": 1
        })
    }

    fn breaking_bad_search_body() -> serde_json::Value {
        serde_json::json!({
            "page": 1,
            "results": [{
                "adult": false,
                "backdrop_path": "/bsNm9z2TJfe0WO3RedPGWQ8mG1X.jpg",
                "genre_ids": [18, 80],
                "id": 1396,
                "origin_country": ["US"],
                "original_language": "en",
                "original_name": "Breaking Bad",
                "overview": "A high school chemistry teacher diagnosed with inoperable cancer turns to manufacturing and selling methamphetamine.",
                "popularity": 298.884,
                "poster_path": "/ggFHVNu6YYI5L9pCfOacjizRGt.jpg",
                "first_air_date": "2008-01-20",
                "name": "Breaking Bad",
                "vote_average": 8.9,
                "vote_count": 11536
            }],
            "total_pages": 1,
            "total_results": 1
        })
    }

    fn inception_detail_body() -> serde_json::Value {
        serde_json::json!({
            "adult": false,
            "backdrop_path": "/8ZTVqvKDQ8emSGUEMjsS4yHAwrp.jpg",
            "budget": 160000000,
            "revenue": 829895144,
            "status": "Released",
            "tagline": "Your mind is the scene of the crime.",
            "genres": [
                {"id": 28, "name": "Action"},
                {"id": 878, "name": "Science Fiction"},
                {"id": 12, "name": "Adventure"}
            ],
            "id": 27205,
            "original_language": "en",
            "origin_country": ["US"],
            "original_title": "Inception",
            "overview": "Cobb, a skilled thief who commits corporate espionage by infiltrating the subconscious of his targets is offered a chance to regain his old life.",
            "popularity": 85.312,
            "poster_path": "/oYuLEt3zVCKq57qu2F8dT7NIa6f.jpg",
            "production_companies": [{"id": 923, "name": "Legendary Pictures"}],
            "release_date": "2010-07-15",
            "runtime": 148,
            "title": "Inception",
            "vote_average": 8.4,
            "vote_count": 35947,
            "external_ids": {"imdb_id": "tt1375666", "wikidata_id": "Q25188"},
            "videos": {
                "results": [
                    {"name": "Inception Trailer", "key": "YoHD9XEInc0", "site": "YouTube",
                     "type": "Trailer", "official": true, "id": "vid-1"}
                ]
            }
        })
    }

    fn breaking_bad_detail_body() -> serde_json::Value {
        serde_json::json!({
            "adult": false,
            "backdrop_path": "/bsNm9z2TJfe0WO3RedPGWQ8mG1X.jpg",
            "episode_run_time": [47, 45, 50],
            "first_air_date": "2008-01-20",
            "id": 1396,
            "name": "Breaking Bad",
            "number_of_episodes": 62,
            "number_of_seasons": 5,
            "origin_country": ["US"],
            "original_language": "en",
            "original_name": "Breaking Bad",
            "overview": "A high school chemistry teacher diagnosed with inoperable cancer turns to manufacturing and selling methamphetamine.",
            "popularity": 298.884,
            "poster_path": "/ggFHVNu6YYI5L9pCfOacjizRGt.jpg",
            "seasons": [
                {
                    "air_date": "2008-01-20",
                    "episode_count": 7,
                    "id": 3572,
                    "name": "Season 1",
                    "overview": "Walter White's transformation begins.",
                    "poster_path": "/1BP4xYv9ZG4ZVHkL7ocOziBbSYH.jpg",
                    "season_number": 1
                },
                {
                    "air_date": "2008-01-20",
                    "episode_count": 2,
                    "id": 999999,
                    "name": "Specials",
                    "overview": "Special features.",
                    "poster_path": null,
                    "season_number": 0
                }
            ],
            "status": "Ended",
            "type": "Scripted",
            "vote_average": 8.9,
            "vote_count": 11536
        })
    }

    fn empty_search_body() -> serde_json::Value {
        serde_json::json!({
            "page": 1,
            "results": [],
            "total_pages": 1,
            "total_results": 0
        })
    }

    fn inception_release_dates_body() -> serde_json::Value {
        serde_json::json!({
            "id": 27205,
            "results": [
                {
                    "iso_3166_1": "US",
                    "release_dates": [
                        {
                            "certification": "PG-13",
                            "descriptors": [],
                            "iso_639_1": "",
                            "note": "",
                            "release_date": "2010-07-16",
                            "type": 3
                        }
                    ]
                }
            ]
        })
    }

    fn breaking_bad_content_ratings_body() -> serde_json::Value {
        serde_json::json!({
            "id": 1396,
            "results": [
                {
                    "descriptors": [],
                    "iso_3166_1": "US",
                    "rating": "TV-MA"
                }
            ]
        })
    }

    fn breaking_bad_season1_body() -> serde_json::Value {
        serde_json::json!({
            "_id": "5256c89f19c2956eff4f188f",
            "air_date": "2008-01-20",
            "episodes": [
                {
                    "air_date": "2008-01-20",
                    "episode_number": 1,
                    "id": 62085,
                    "name": "Pilot",
                    "overview": "Diagnosed with terminal cancer, quality-of-life turns.",
                    "production_code": "101",
                    "runtime": 58,
                    "season_number": 1,
                    "show_id": 1396,
                    "still_path": "/b5Hu0M0BvWblZfMfYgYR8keUuI.jpg",
                    "vote_average": 8.1,
                    "vote_count": 2799,
                    "episode_type": "series_premiere"
                },
                {
                    "air_date": "2008-01-27",
                    "episode_number": 2,
                    "id": 62086,
                    "name": "Cat's in the Bag...",
                    "overview": "A deadly encounter leaves Walt and Jesse...",
                    "production_code": "102",
                    "runtime": 48,
                    "season_number": 1,
                    "show_id": 1396,
                    "still_path": "/duoDJAA8mOoqvO9bdmCy7vXQYCu.jpg",
                    "vote_average": 8.2,
                    "vote_count": 2702,
                    "episode_type": "standard"
                }
            ],
            "name": "Season 1",
            "overview": "Walter White's transformation begins.",
            "season_number": 1,
            "videos": {
                "results": [
                    {
                        "id": "season-video-1",
                        "key": "SeasonOneTrailerKey",
                        "name": "Season 1 Trailer",
                        "official": true,
                        "site": "YouTube",
                        "type": "Trailer"
                    }
                ]
            }
        })
    }

    fn error_body(status_code: i32, message: &str) -> serde_json::Value {
        serde_json::json!({
            "status_code": status_code,
            "status_message": message
        })
    }

    /// Set up a mock server and a `TmdbProvider` pointed at it.
    ///
    /// The mock server URI is appended with `/3` so that `api_url("search/movie")`
    /// produces a path of `/3/search/movie`, matching wiremock's path matchers.
    async fn mock_setup() -> (MockServer, TmdbProvider) {
        let server = MockServer::start().await;
        let client = crate::http_client::build_test_http_client();
        let base = format!("{}/3", server.uri());
        let provider = TmdbProvider::with_mock_base(MockBaseConfig {
            access_token: "test-token".into(),
            client,
            base_url: base,
            language: "en-US".into(),
        });
        (server, provider)
    }

    // -- canonical provider id ---------------------------------------------

    #[tokio::test]
    async fn tmdb_canonical_provider_id_scopes_bare_ids_and_passes_through_scoped() {
        let (_, provider) = mock_setup().await;
        // Bare id is prefixed per library type.
        assert_eq!(
            provider.canonical_provider_id("12345", &LibraryType::Movie),
            "tmdb-movie-12345"
        );
        assert_eq!(
            provider.canonical_provider_id("12345", &LibraryType::Tv),
            "tmdb-tv-12345"
        );
        // Already-scoped ids pass through unchanged, regardless of library type.
        assert_eq!(
            provider.canonical_provider_id("tmdb-movie-12345", &LibraryType::Movie),
            "tmdb-movie-12345"
        );
        assert_eq!(
            provider.canonical_provider_id("tmdb-movie-12345", &LibraryType::Tv),
            "tmdb-movie-12345"
        );
        assert_eq!(
            provider.canonical_provider_id("tmdb-tv-99", &LibraryType::Movie),
            "tmdb-tv-99"
        );
        // Non-movie/tv library types fall back to identity (TMDb doesn't cover them).
        assert_eq!(
            provider.canonical_provider_id("12345", &LibraryType::Music),
            "12345"
        );
    }

    // -- search tests -------------------------------------------------------

    #[tokio::test]
    async fn tmdb_search_movie_returns_expected_results() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Inception"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(inception_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tmdb-movie-27205");
        assert_eq!(results[0].title, "Inception");
        assert_eq!(results[0].year, Some(2010));
        assert_eq!(results[0].media_type, ProviderMediaType::Movie);
    }

    #[tokio::test]
    async fn tmdb_search_with_details_returns_overview_and_poster() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Inception"))
            .respond_with(ResponseTemplate::new(200).set_body_json(inception_search_body()))
            .mount(&server)
            .await;

        let hits = provider
            .search_with_details("Inception", &LibraryType::Movie)
            .await
            .expect("search should succeed");
        assert_eq!(hits.len(), 1);
        assert!(hits[0]
            .overview
            .as_deref()
            .is_some_and(|value| value.contains("Cobb")));
        assert!(hits[0]
            .poster_url
            .as_deref()
            .is_some_and(|value| value.contains("image.tmdb.org")));
    }

    #[tokio::test]
    async fn tmdb_fetch_summary_uses_the_single_detail_call() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .respond_with(ResponseTemplate::new(200).set_body_json(inception_detail_body()))
            .mount(&server)
            .await;

        let summary = provider
            .fetch_summary("tmdb-movie-27205")
            .await
            .expect("summary should succeed");
        assert_eq!(summary.title, "Inception");
        assert_eq!(summary.year, Some(2010));
        assert_eq!(summary.runtime, Some(148));
        assert!(summary
            .overview
            .as_deref()
            .is_some_and(|v| v.contains("Cobb")));
        assert!(summary
            .poster_url
            .as_deref()
            .is_some_and(|v| v.contains("image.tmdb.org")));
    }

    #[tokio::test]
    async fn tmdb_search_tv_returns_expected_results() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/tv"))
            .and(query_param("query", "Breaking Bad"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(breaking_bad_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Breaking Bad", &LibraryType::Tv)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tmdb-tv-1396");
        assert_eq!(results[0].title, "Breaking Bad");
        assert_eq!(results[0].year, Some(2008));
        assert_eq!(results[0].media_type, ProviderMediaType::Tv);
    }

    #[tokio::test]
    async fn tmdb_search_empty_results_for_unknown_query() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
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
    async fn tmdb_search_returns_not_found_for_404() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .respond_with(ResponseTemplate::new(404).set_body_json(error_body(
                34,
                "The resource you requested could not be found.",
            )))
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
    async fn tmdb_search_returns_invalid_credential_for_401() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .respond_with(
                ResponseTemplate::new(401).set_body_json(error_body(7, "Invalid API key")),
            )
            .mount(&server)
            .await;

        let err = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect_err("should error on 401");

        assert!(
            matches!(&err, ProviderError::InvalidCredentials(msg) if msg.contains("authentication")),
            "expected InvalidCredentials(auth), got {err:?}"
        );
    }

    /// Issue 1: the startup credential probe hits a cheap authenticated
    /// endpoint — a 401 must surface as InvalidCredentials so the service
    /// builder can disable the provider at boot.
    #[tokio::test]
    async fn tmdb_validate_credentials_rejects_bad_token() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/configuration"))
            .respond_with(
                ResponseTemplate::new(401).set_body_json(error_body(7, "Invalid API key")),
            )
            .mount(&server)
            .await;

        let err = provider
            .validate_credentials()
            .await
            .expect_err("bad token must fail the probe");
        assert!(
            matches!(&err, ProviderError::InvalidCredentials(_)),
            "expected InvalidCredentials, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_validate_credentials_accepts_valid_token() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "images": { "base_url": "http://image.tmdb.org/t/p/" }
            })))
            .mount(&server)
            .await;

        provider
            .validate_credentials()
            .await
            .expect("valid token must pass the probe");
    }

    #[tokio::test]
    async fn tmdb_search_returns_rate_limited_for_429() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .respond_with(ResponseTemplate::new(429))
            .mount(&server)
            .await;

        let err = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect_err("should error on 429");

        assert!(
            matches!(&err, ProviderError::RateLimited(msg) if msg.contains("rate limit")),
            "expected RateLimited(rate limit), got {err:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_search_retries_429_then_succeeds() {
        let (server, provider) = mock_setup().await;

        // First two attempts get a transient 429; the mock then expires
        // (`up_to_n_times(2)`) and the success mock — mounted after, so it
        // only wins ties once the 429 mock stops matching — answers the third
        // attempt. `get_json`'s retry is what turns this into a success
        // instead of `RateLimited`.
        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Inception"))
            .respond_with(ResponseTemplate::new(429))
            .up_to_n_times(2)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Inception"))
            .respond_with(ResponseTemplate::new(200).set_body_json(inception_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect("429s must be retried transparently");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tmdb-movie-27205");
    }

    #[tokio::test]
    async fn tmdb_search_malformed_response_does_not_panic() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .respond_with(ResponseTemplate::new(200).set_body_string("not valid json at all"))
            .mount(&server)
            .await;

        let err = provider
            .search("Inception", &LibraryType::Movie)
            .await
            .expect_err("should error on malformed response");

        assert!(
            matches!(&err, ProviderError::ProviderFailure(msg) if msg.contains("failed to parse")),
            "expected ProviderFailure(parse error), got {err:?}"
        );
    }

    // -- fetch_details tests ------------------------------------------------

    #[tokio::test]
    async fn tmdb_fetch_details_movie_returns_full_metadata() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(inception_detail_body()))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205/release_dates"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(inception_release_dates_body()))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tmdb-movie-27205");
        assert_eq!(meta.title, "Inception");
        assert_eq!(meta.year, Some(2010));
        assert_eq!(meta.media_type, ProviderMediaType::Movie);
        assert_eq!(meta.runtime, Some(148));
        assert_eq!(meta.content_rating.as_deref(), Some("PG-13"));
        assert!(meta.overview.as_ref().unwrap().contains("infiltrating"));
        assert_eq!(meta.release_date.as_deref(), Some("2010-07-15"));
        assert!((meta.vote_average.unwrap() - 8.4).abs() < 0.01);
        assert_eq!(meta.vote_count, Some(35947));
        assert_eq!(meta.provider, "tmdb");
        // Poster URL should be a full URL pointing at the original image.
        let poster = meta.poster_url.expect("poster_url should be present");
        assert!(poster.starts_with("https://image.tmdb.org/t/p/original"));
        assert!(poster.contains("oYuLEt3zVCKq57qu2F8dT7NIa6f"));

        //  poster + backdrop artwork variants ride along in the same
        // detail payload (`backdrop_path`) — zero extra requests.
        assert_eq!(
            meta.images,
            vec![
                crate::ProviderImage::new(
                    format!("{TMDB_IMAGE_BASE}/oYuLEt3zVCKq57qu2F8dT7NIa6f.jpg"),
                    "poster"
                ),
                crate::ProviderImage::new(
                    format!("{TMDB_IMAGE_BASE}/8ZTVqvKDQ8emSGUEMjsS4yHAwrp.jpg"),
                    "backdrop"
                ),
            ]
        );

        // No-waste harvest: external_ids → remote_ids, companies, tagline, budget.
        assert_eq!(
            meta.remote_ids,
            vec![
                crate::ProviderRemoteId {
                    source: "imdb".to_owned(),
                    id: "tt1375666".to_owned(),
                },
                crate::ProviderRemoteId {
                    source: "wikidata".to_owned(),
                    id: "Q25188".to_owned(),
                },
            ]
        );
        assert_eq!(meta.companies.len(), 1);
        assert_eq!(meta.companies[0].name, "Legendary Pictures");
        assert_eq!(
            meta.tagline.as_deref(),
            Some("Your mind is the scene of the crime.")
        );
        assert_eq!(meta.budget, Some(160000000));
        assert_eq!(meta.status.as_deref(), Some("Released"));
        // Videos → trailers, with the YouTube URL resolved from key+site.
        assert_eq!(meta.trailers.len(), 1);
        assert_eq!(
            meta.trailers[0].url.as_deref(),
            Some("https://www.youtube.com/watch?v=YoHD9XEInc0")
        );
        assert_eq!(meta.trailers[0].kind.as_deref(), Some("Trailer"));
    }

    #[tokio::test]
    async fn tmdb_fetch_details_tv_returns_full_metadata() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/tv/1396"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(breaking_bad_detail_body()))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/3/tv/1396/content_ratings"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(breaking_bad_content_ratings_body()),
            )
            .mount(&server)
            .await;

        // D9: per-season episode fan-out — `tv/{id}/season/1` returns episodes.
        Mock::given(method("GET"))
            .and(path("/3/tv/1396/season/1"))
            .and(query_param("language", "en-US"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(breaking_bad_season1_body()))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-tv-1396")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tmdb-tv-1396");
        assert_eq!(meta.title, "Breaking Bad");
        assert_eq!(meta.year, Some(2008));
        assert_eq!(meta.media_type, ProviderMediaType::Tv);
        assert_eq!(meta.content_rating.as_deref(), Some("TV-MA"));
        // First episode runtime from the array [47, 45, 50].
        assert_eq!(meta.runtime, Some(47));
        assert!(meta.overview.as_ref().unwrap().contains("chemistry"));
        assert_eq!(meta.release_date.as_deref(), Some("2008-01-20"));
        assert!((meta.vote_average.unwrap() - 8.9).abs() < 0.01);
        assert_eq!(meta.vote_count, Some(11536));
        assert_eq!(meta.provider, "tmdb");

        //  poster + backdrop artwork variants from the same payload.
        assert_eq!(
            meta.images,
            vec![
                crate::ProviderImage::new(
                    format!("{TMDB_IMAGE_BASE}/ggFHVNu6YYI5L9pCfOacjizRGt.jpg"),
                    "poster"
                ),
                crate::ProviderImage::new(
                    format!("{TMDB_IMAGE_BASE}/bsNm9z2TJfe0WO3RedPGWQ8mG1X.jpg"),
                    "backdrop"
                ),
            ]
        );

        // D9: season 1 carries its two episodes; the Specials season (0) is
        // surfaced with metadata but its episodes are not backfilled (parity
        // with the TVDb mapper), and season ids are kept per provider.
        assert_eq!(meta.seasons.len(), 2, "season 1 + specials surfaced");
        let s1 = meta
            .seasons
            .iter()
            .find(|s| s.season_number == 1)
            .expect("season 1 present");
        assert_eq!(s1.provider_id.as_deref(), Some("3572"));
        assert_eq!(s1.name.as_deref(), Some("Season 1"));
        assert_eq!(s1.episodes.len(), 2, "season 1 episodes populated");
        assert_eq!(s1.episodes[0].name.as_deref(), Some("Pilot"));
        assert_eq!(s1.episodes[0].episode_number, 1);
        assert_eq!(s1.episodes[0].provider_id.as_deref(), Some("62085"));
        assert_eq!(s1.episodes[0].runtime, Some(58));
        assert_eq!(
            s1.episodes[0].episode_type.as_deref(),
            Some("series_premiere"),
            "TMDb episode_type is preserved distinct from finale_type"
        );
        assert_eq!(s1.episodes[1].name.as_deref(), Some("Cat's in the Bag..."));
        assert_eq!(s1.episodes[1].episode_number, 2);
        assert_eq!(
            s1.episodes[1].still_url.as_deref(),
            Some("https://image.tmdb.org/t/p/original/duoDJAA8mOoqvO9bdmCy7vXQYCu.jpg"),
            "still_path resolves to a full image URL"
        );
        let specials = meta
            .seasons
            .iter()
            .find(|s| s.season_number == 0)
            .expect("specials season surfaced");
        assert!(
            specials.episodes.is_empty(),
            "specials episodes not backfilled"
        );

        // Season-1 trailers harvested via `append_to_response=videos` on the
        // per-season fan-out (seasons are first-class).
        assert_eq!(s1.trailers.len(), 1, "season 1 trailer populated");
        assert_eq!(s1.trailers[0].name.as_deref(), Some("Season 1 Trailer"));
        assert_eq!(
            s1.trailers[0].url.as_deref(),
            Some("https://www.youtube.com/watch?v=SeasonOneTrailerKey")
        );
    }

    #[tokio::test]
    async fn tmdb_fetch_details_movie_without_release_dates_has_no_content_rating() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(inception_detail_body()))
            .mount(&server)
            .await;

        // Release-dates endpoint returns an empty results list.
        Mock::given(method("GET"))
            .and(path("/3/movie/27205/release_dates"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"id": 27205, "results": []})),
            )
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.title, "Inception");
        assert_eq!(meta.content_rating, None, "no ratings should map to None");
    }

    #[tokio::test]
    async fn tmdb_fetch_details_succeeds_when_release_dates_fails() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(inception_detail_body()))
            .mount(&server)
            .await;

        // Release-dates endpoint errors — the details fetch must still succeed.
        Mock::given(method("GET"))
            .and(path("/3/movie/27205/release_dates"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details should succeed despite release-dates failure");

        assert_eq!(meta.title, "Inception");
        assert_eq!(
            meta.content_rating, None,
            "failed ratings call maps to None"
        );
    }

    #[tokio::test]
    async fn tmdb_fetch_details_tv_succeeds_when_content_ratings_fails() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/tv/1396"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(breaking_bad_detail_body()))
            .mount(&server)
            .await;

        // Content-ratings endpoint errors — the details fetch must still succeed.
        Mock::given(method("GET"))
            .and(path("/3/tv/1396/content_ratings"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-tv-1396")
            .await
            .expect("fetch_details should succeed despite content-ratings failure");

        assert_eq!(meta.title, "Breaking Bad");
        assert_eq!(
            meta.content_rating, None,
            "failed ratings call maps to None"
        );
    }

    // -- content-rating selection unit tests ---------------------------------

    #[test]
    fn pick_certification_prefers_us_but_falls_back_when_us_has_none() {
        let results = vec![
            TmdbReleaseDatesResult {
                // US entry present but carries no certifications.
                iso_3166_1: Some("US".to_owned()),
                release_dates: vec![],
            },
            TmdbReleaseDatesResult {
                iso_3166_1: Some("GB".to_owned()),
                release_dates: vec![TmdbReleaseDateEntry {
                    certification: Some("PG".to_owned()),
                }],
            },
        ];

        assert_eq!(
            TmdbProvider::pick_certification(&results).as_deref(),
            Some("PG"),
            "empty US entry must not block the fallback to other entries"
        );
    }

    #[test]
    fn pick_certification_returns_none_when_no_certifications_exist() {
        assert_eq!(TmdbProvider::pick_certification(&[]), None);
        assert_eq!(
            TmdbProvider::pick_certification(&[TmdbReleaseDatesResult {
                iso_3166_1: Some("US".to_owned()),
                release_dates: vec![TmdbReleaseDateEntry {
                    certification: None
                }],
            }]),
            None,
            "entries without certifications must map to None"
        );
    }

    #[test]
    fn pick_tv_rating_prefers_us_but_falls_back_when_us_has_none() {
        let results = vec![
            TmdbContentRatingEntry {
                iso_3166_1: Some("US".to_owned()),
                rating: None,
            },
            TmdbContentRatingEntry {
                iso_3166_1: Some("GB".to_owned()),
                rating: Some("15".to_owned()),
            },
        ];

        assert_eq!(
            TmdbProvider::pick_tv_rating(&results).as_deref(),
            Some("15"),
            "empty US entry must not block the fallback to other entries"
        );
    }

    #[tokio::test]
    async fn tmdb_fetch_details_returns_not_found_for_unknown_id() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/99999999"))
            .respond_with(ResponseTemplate::new(404).set_body_json(error_body(34, "not found")))
            .mount(&server)
            .await;

        let err = provider
            .fetch_details("tmdb-movie-99999999")
            .await
            .expect_err("should error on unknown ID");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "tmdb-movie-99999999"),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn tmdb_fetch_details_returns_not_found_for_malformed_provider_id() {
        let (_, provider) = mock_setup().await;

        // An unrecognised prefix — no HTTP request should be made.
        let err = provider
            .fetch_details("not-a-tmdb-id")
            .await
            .expect_err("should error on unknown prefix");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "not-a-tmdb-id"),
            "expected NotFound, got {err:?}"
        );

        // Verify no mock was hit (no mocks were mounted).
    }

    #[tokio::test]
    async fn tmdb_fetch_details_movie_harvests_people_remote_ids() {
        let (server, provider) = mock_setup().await;

        // Movie with cast + crew; person id 1 appears twice (cast + a second
        // cast entry) to prove the dedupe (one `/person/{id}` call each).
        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "title": "Inception",
                "release_date": "2010-07-15",
                "genres": [{"id": 28, "name": "Action"}],
                "credits": {
                    "cast": [
                        {"id": 1, "name": "Leonardo DiCaprio", "character": "Cobb", "order": 0},
                        {"id": 2, "name": "Joseph Gordon-Levitt", "character": "Arthur", "order": 1},
                        {"id": 1, "name": "Leonardo DiCaprio", "character": "Cobb", "order": 0}
                    ],
                    "crew": [
                        {"id": 3, "name": "Christopher Nolan", "job": "Director"}
                    ]
                }
            })))
            .mount(&server)
            .await;

        // Person details carry the IMDb bridge for some, but not all, people.
        Mock::given(method("GET"))
            .and(path("/3/person/1"))
            .and(header("Authorization", "Bearer test-token"))
            .and(query_param("language", "en-US"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 1,
                "imdb_id": "tt0000111"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/3/person/3"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 3,
                "imdb_id": "tt0000333"
            })))
            .mount(&server)
            .await;
        // Person 2 is NOT mocked → the lenient path leaves its ids empty.

        let meta = provider
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.cast.len(), 3);
        assert_eq!(
            meta.cast[0].remote_ids,
            vec![crate::ProviderRemoteId {
                source: "imdb".to_owned(),
                id: "tt0000111".to_owned(),
            }]
        );
        // Duplicate person id 1 got the same harvest; unmocked person 2 empty.
        assert_eq!(meta.cast[2].remote_ids, meta.cast[0].remote_ids);
        assert!(meta.cast[1].remote_ids.is_empty());
        // Crew member also carries the IMDb bridge.
        assert_eq!(meta.crew.len(), 1);
        assert_eq!(
            meta.crew[0].remote_ids,
            vec![crate::ProviderRemoteId {
                source: "imdb".to_owned(),
                id: "tt0000333".to_owned(),
            }]
        );
        assert_eq!(meta.genres.len(), 1);
        assert!(meta.genres[0].remote_ids.is_empty());
    }

    #[tokio::test]
    async fn tmdb_person_harvest_is_concurrent_not_serial() {
        let (server, provider) = mock_setup().await;

        // A movie with a large cast; every person endpoint sleeps 250ms. The
        // old serial harvest took N sequential round trips (~4s for 16
        // people); the bounded fan-out must finish in ~2 rounds (~500ms). The
        // generous 2.5s bound keeps slow CI from flaking while still failing
        // a serial regression (which would take ≥ 4s).
        let cast: Vec<serde_json::Value> = (0..16)
            .map(|i| {
                serde_json::json!({
                    "id": i,
                    "name": format!("Person {i}"),
                    "character": "Role",
                    "order": i
                })
            })
            .collect();
        Mock::given(method("GET"))
            .and(path("/3/movie/999999"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "title": "Ensemble",
                "release_date": "2020-01-01",
                "genres": [],
                "credits": {"cast": cast, "crew": []}
            })))
            .mount(&server)
            .await;
        for i in 0..16 {
            Mock::given(method("GET"))
                .and(path(format!("/3/person/{i}")))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_delay(Duration::from_millis(250))
                        .set_body_json(serde_json::json!({
                            "id": i,
                            "imdb_id": format!("tt0000{i:04}")
                        })),
                )
                .mount(&server)
                .await;
        }

        let start = std::time::Instant::now();
        let meta = provider
            .fetch_details("tmdb-movie-999999")
            .await
            .expect("fetch_details should succeed");
        let elapsed = start.elapsed();

        assert_eq!(meta.cast.len(), 16);
        assert_eq!(meta.cast[0].remote_ids[0].id, "tt00000000");
        assert_eq!(meta.cast[15].remote_ids[0].id, "tt00000015");
        assert!(
            elapsed < Duration::from_millis(2500),
            "16 person fetches at 250ms each must run concurrently (bounded fan-out) — serial would take ~4s, took {elapsed:?}"
        );
    }

    // -- trait-object tests -------------------------------------------------

    #[tokio::test]
    async fn tmdb_search_through_trait_object_works() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Inception"))
            .respond_with(ResponseTemplate::new(200).set_body_json(inception_search_body()))
            .mount(&server)
            .await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let results = trait_obj
            .search("Inception", &LibraryType::Movie)
            .await
            .expect("search through trait object should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Inception");
        assert_eq!(results[0].provider_id, "tmdb-movie-27205");
    }

    #[tokio::test]
    async fn tmdb_fetch_details_through_trait_object_works() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .respond_with(ResponseTemplate::new(200).set_body_json(inception_detail_body()))
            .mount(&server)
            .await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let meta = trait_obj
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details through trait object should succeed");

        assert_eq!(meta.title, "Inception");
        assert_eq!(meta.year, Some(2010));
    }
}
