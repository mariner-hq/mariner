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
use reqwest::StatusCode;
use serde::Deserialize;
use std::time::Duration;

use crate::metadata::error::ProviderError;
use crate::metadata::http_client::{build_http_client, HttpClient};
use crate::metadata::traits::{MatchProvider, RateLimit};
use crate::metadata::types::{
    ProviderCastMember, ProviderCrewMember, ProviderGenre, ProviderMediaType, ProviderMetadata,
    ProviderSearchResult, ProviderSeason,
};
use crate::models::LibraryType;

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
/// Example: `tmdb-tv-1396` represents TMDb TV series ID 1396 (Example Title).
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
    overview: Option<String>,
    #[serde(default)]
    runtime: Option<i32>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: Option<i32>,
    #[serde(default)]
    genres: Vec<TmdbGenre>,
    #[serde(default)]
    credits: Option<TmdbCredits>,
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
    poster_path: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    /// Array of episode runtimes in minutes — use the first if present.
    #[serde(default)]
    episode_run_time: Vec<i32>,
    #[serde(default)]
    vote_average: Option<f64>,
    #[serde(default)]
    vote_count: Option<i32>,
    #[serde(default)]
    genres: Vec<TmdbGenre>,
    #[serde(default)]
    seasons: Vec<TmdbSeason>,
    #[serde(default)]
    credits: Option<TmdbCredits>,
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
/// use mariner_core::metadata::tmdb::TmdbProvider;
///
/// let provider = TmdbProvider::new("your_access_token".into());
/// ```
pub struct TmdbProvider {
    /// Reusable HTTP client with timeouts and connection pooling.
    client: HttpClient,
    /// TMDb API Read Access Token (Bearer token).  Not the v3 `api_key`.
    access_token: String,
    /// Base URL for API requests.  Defaults to `https://api.themoviedb.org/3`.
    /// Overridable in tests via `with_mock_base`.
    base_url: String,
    /// Language tag for metadata (BCP 47, e.g. "en-US", "fr-FR").
    /// Passed as the `language` query parameter to TMDb API calls.
    language: String,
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

impl TmdbProvider {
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
    /// If the path is `None` or empty, returns `None`.  Otherwise prepends
    /// `TMDB_IMAGE_BASE`.
    fn poster_url(path: Option<&str>) -> Option<String> {
        let p = path?;
        if p.is_empty() {
            None
        } else {
            Some(format!("{TMDB_IMAGE_BASE}{p}"))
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

    /// Send a GET request to TMDb, check for known error status codes, and
    /// deserialize the response body.
    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ProviderError> {
        let url = self.api_url(path);

        let response = self
            .client
            .get(&url)
            .header("Authorization", self.auth_header())
            .query(query)
            .send()
            .await
            .map_err(|e| ProviderError::ProviderFailure(format!("HTTP request failed: {e}")))?;

        let status = response.status();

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
            // the caller passes it — we don't have it here.  The caller
            // handles the NotFound message wrapping.
            return Err(ProviderError::NotFound(format!(
                "TMDb returned 404 for {path}"
            )));
        }

        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(ProviderError::RateLimited(
                "TMDb rate limit exceeded".to_string(),
            ));
        }

        if !status.is_success() {
            return Err(ProviderError::ProviderFailure(format!(
                "TMDb returned HTTP {status}"
            )));
        }

        response.json().await.map_err(|e| {
            ProviderError::ProviderFailure(format!("failed to parse TMDb response: {e}"))
        })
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
        Some(RateLimit {
            requests: 40,
            window: Duration::from_secs(1),
            source: "TMDb docs § Rate Limiting — ~40 req/s soft ceiling",
        })
    }

    async fn search(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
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

        let results: Vec<ProviderSearchResult> = body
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

                ProviderSearchResult {
                    provider_id: format!("{prefix}{}", r.id),
                    title,
                    year,
                    media_type: provider_media_type.clone(),
                }
            })
            .collect();

        if results.is_empty() {
            // Match the stub provider's contract: zero results = NotFound,
            // so callers don't need to know which concrete provider they're
            // talking to just to handle "nothing matched."
            return Err(ProviderError::NotFound(query.to_string()));
        }

        Ok(results)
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
                let movie_params = &[("language", lang), ("append_to_response", "credits")];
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
                    })
                    .collect();

                let (cast, crew) = if let Some(credits) = detail.credits {
                    let cast: Vec<ProviderCastMember> = credits
                        .cast
                        .into_iter()
                        .map(|c| ProviderCastMember {
                            provider_id: Some(c.id.to_string()),
                            name: c.name,
                            character: c.character,
                            order: c.order,
                            image_url: c.profile_path.map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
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
                        })
                        .collect();
                    (cast, crew)
                } else {
                    (vec![], vec![])
                };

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
                    vote_count: detail.vote_count.map(|c| c as i64),
                    content_rating,
                    genres,
                    cast,
                    crew,
                    seasons: vec![],
                    artist_credits: vec![],
                })
            }
            ProviderMediaType::Tv => {
                // Fire the details and content-ratings requests concurrently —
                // same reasoning as the movie branch above.
                // `append_to_response=credits` nests cast + crew in the response.
                let details_path = format!("tv/{tmdb_id}");
                let rating_path = format!("tv/{tmdb_id}/content_ratings");
                let lang = self.language.as_str();
                let tv_params = &[("language", lang), ("append_to_response", "credits")];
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
                    })
                    .collect();

                let seasons: Vec<ProviderSeason> = detail
                    .seasons
                    .into_iter()
                    .map(|s| ProviderSeason {
                        season_number: s.season_number,
                        episode_count: s.episode_count,
                        provider_id: Some(s.id.to_string()),
                        name: s.name,
                        poster_url: Self::poster_url(s.poster_path.as_deref()),
                        overview: s.overview,
                    })
                    .collect();

                let (cast, crew) = if let Some(credits) = detail.credits {
                    let cast: Vec<ProviderCastMember> = credits
                        .cast
                        .into_iter()
                        .map(|c| ProviderCastMember {
                            provider_id: Some(c.id.to_string()),
                            name: c.name,
                            character: c.character,
                            order: c.order,
                            image_url: c.profile_path.map(|p| format!("{TMDB_IMAGE_BASE}{p}")),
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
                        })
                        .collect();
                    (cast, crew)
                } else {
                    (vec![], vec![])
                };

                Ok(ProviderMetadata {
                    provider_id: provider_id.to_string(),
                    title: detail.name.unwrap_or_default(),
                    year,
                    media_type: ProviderMediaType::Tv,
                    runtime,
                    overview: detail.overview,
                    poster_url: Self::poster_url(detail.poster_path.as_deref()),
                    provider: "tmdb".to_string(),
                    release_date: detail.first_air_date,
                    vote_average: detail.vote_average,
                    vote_count: detail.vote_count.map(|c| c as i64),
                    content_rating,
                    genres,
                    cast,
                    crew,
                    seasons,
                    artist_credits: vec![],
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

    fn example_movie_search_body() -> serde_json::Value {
        serde_json::json!({
            "page": 1,
            "results": [{
                "adult": false,
                "backdrop_path": "/8ZTVqvKDQ8emSGUEMjsS4yHAwrp.jpg",
                "genre_ids": [28, 878, 12],
                "id": 27205,
                "original_language": "en",
                "original_title": "Example Title",
                "overview": "Cobb, a skilled thief who commits corporate espionage by infiltrating the subconscious of his targets is offered a chance to regain his old life.",
                "popularity": 85.312,
                "poster_path": "/oYuLEt3zVCKq57qu2F8dT7NIa6f.jpg",
                "release_date": "2010-07-15",
                "title": "Example Title",
                "video": false,
                "vote_average": 8.4,
                "vote_count": 35947
            }],
            "total_pages": 1,
            "total_results": 1
        })
    }

    fn example_tv_search_body() -> serde_json::Value {
        serde_json::json!({
            "page": 1,
            "results": [{
                "adult": false,
                "backdrop_path": "/bsNm9z2TJfe0WO3RedPGWQ8mG1X.jpg",
                "genre_ids": [18, 80],
                "id": 1396,
                "origin_country": ["US"],
                "original_language": "en",
                "original_name": "Example Title",
                "overview": "A high school chemistry teacher diagnosed with inoperable cancer turns to manufacturing and selling methamphetamine.",
                "popularity": 298.884,
                "poster_path": "/ggFHVNu6YYI5L9pCfOacjizRGt.jpg",
                "first_air_date": "2008-01-20",
                "name": "Example Title",
                "vote_average": 8.9,
                "vote_count": 11536
            }],
            "total_pages": 1,
            "total_results": 1
        })
    }

    fn example_movie_detail_body() -> serde_json::Value {
        serde_json::json!({
            "adult": false,
            "backdrop_path": "/8ZTVqvKDQ8emSGUEMjsS4yHAwrp.jpg",
            "budget": 160000000,
            "genres": [
                {"id": 28, "name": "Action"},
                {"id": 878, "name": "Science Fiction"},
                {"id": 12, "name": "Adventure"}
            ],
            "id": 27205,
            "original_language": "en",
            "original_title": "Example Title",
            "overview": "Cobb, a skilled thief who commits corporate espionage by infiltrating the subconscious of his targets is offered a chance to regain his old life.",
            "popularity": 85.312,
            "poster_path": "/oYuLEt3zVCKq57qu2F8dT7NIa6f.jpg",
            "release_date": "2010-07-15",
            "runtime": 148,
            "title": "Example Title",
            "vote_average": 8.4,
            "vote_count": 35947
        })
    }

    fn example_tv_detail_body() -> serde_json::Value {
        serde_json::json!({
            "adult": false,
            "backdrop_path": "/bsNm9z2TJfe0WO3RedPGWQ8mG1X.jpg",
            "episode_run_time": [47, 45, 50],
            "first_air_date": "2008-01-20",
            "id": 1396,
            "name": "Example Title",
            "number_of_episodes": 62,
            "number_of_seasons": 5,
            "origin_country": ["US"],
            "original_language": "en",
            "original_name": "Example Title",
            "overview": "A high school chemistry teacher diagnosed with inoperable cancer turns to manufacturing and selling methamphetamine.",
            "popularity": 298.884,
            "poster_path": "/ggFHVNu6YYI5L9pCfOacjizRGt.jpg",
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

    fn example_title_release_dates_body() -> serde_json::Value {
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

    fn example_title_content_ratings_body() -> serde_json::Value {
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
        let client = crate::metadata::http_client::build_test_http_client();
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
            .and(query_param("query", "Example Title"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tmdb-movie-27205");
        assert_eq!(results[0].title, "Example Title");
        assert_eq!(results[0].year, Some(2010));
        assert_eq!(results[0].media_type, ProviderMediaType::Movie);
    }

    #[tokio::test]
    async fn tmdb_search_tv_returns_expected_results() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/tv"))
            .and(query_param("query", "Example Title"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_tv_search_body()))
            .mount(&server)
            .await;

        let results = provider
            .search("Example Title", &LibraryType::Tv)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "tmdb-tv-1396");
        assert_eq!(results[0].title, "Example Title");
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
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect_err("should error on 401");

        assert!(
            matches!(&err, ProviderError::InvalidCredentials(msg) if msg.contains("authentication")),
            "expected InvalidCredentials(auth), got {err:?}"
        );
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
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect_err("should error on 429");

        assert!(
            matches!(&err, ProviderError::RateLimited(msg) if msg.contains("rate limit")),
            "expected RateLimited(rate limit), got {err:?}"
        );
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
            .search("Example Title", &LibraryType::Movie)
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
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_detail_body()))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205/release_dates"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_title_release_dates_body()))
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tmdb-movie-27205");
        assert_eq!(meta.title, "Example Title");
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
    }

    #[tokio::test]
    async fn tmdb_fetch_details_tv_returns_full_metadata() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/tv/1396"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_tv_detail_body()))
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/3/tv/1396/content_ratings"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(example_title_content_ratings_body()),
            )
            .mount(&server)
            .await;

        let meta = provider
            .fetch_details("tmdb-tv-1396")
            .await
            .expect("fetch_details should succeed");

        assert_eq!(meta.provider_id, "tmdb-tv-1396");
        assert_eq!(meta.title, "Example Title");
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
    }

    #[tokio::test]
    async fn tmdb_fetch_details_movie_without_release_dates_has_no_content_rating() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_detail_body()))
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

        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.content_rating, None, "no ratings should map to None");
    }

    #[tokio::test]
    async fn tmdb_fetch_details_succeeds_when_release_dates_fails() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .and(header("Authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_detail_body()))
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

        assert_eq!(meta.title, "Example Title");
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
            .respond_with(ResponseTemplate::new(200).set_body_json(example_tv_detail_body()))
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

        assert_eq!(meta.title, "Example Title");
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

    // -- trait-object tests -------------------------------------------------

    #[tokio::test]
    async fn tmdb_search_through_trait_object_works() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/search/movie"))
            .and(query_param("query", "Example Title"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_search_body()))
            .mount(&server)
            .await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let results = trait_obj
            .search("Example Title", &LibraryType::Movie)
            .await
            .expect("search through trait object should succeed");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Example Title");
        assert_eq!(results[0].provider_id, "tmdb-movie-27205");
    }

    #[tokio::test]
    async fn tmdb_fetch_details_through_trait_object_works() {
        let (server, provider) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/3/movie/27205"))
            .respond_with(ResponseTemplate::new(200).set_body_json(example_movie_detail_body()))
            .mount(&server)
            .await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let meta = trait_obj
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details through trait object should succeed");

        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(2010));
    }
}
