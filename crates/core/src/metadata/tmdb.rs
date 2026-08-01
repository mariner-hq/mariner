//! TMDb metadata provider.
//!
//! Implements [`MetadataProvider`] against The Movie Database (TMDb) v3 API.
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

use super::http_client::{build_http_client, HttpClient};
use crate::metadata::{
    MetadataProvider, ProviderError, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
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
/// use mariner_core::metadata::MetadataProvider;
///
/// let provider = TmdbProvider::new("your-access-token".to_string())?;
/// let results = provider.search("Example Title", &LibraryType::Movie).await?;
/// ```
pub struct TmdbProvider {
    /// The shared HTTP client used for all requests.
    client: HttpClient,
    /// TMDb API Read Access Token (Bearer token).
    access_token: String,
    /// Override API base URL — used in tests with a mock server.
    #[cfg(test)]
    base_url: Option<String>,
}

/// Configuration for [`TmdbProvider::with_mock_base`].
///
/// Bundle the three required parameters into a single struct so the
/// constructor stays at two parameters (ADR-020).
#[cfg(test)]
pub struct MockBaseConfig {
    /// TMDb API Read Access Token (Bearer token).
    pub access_token: String,
    /// HTTP client (typically pointed at a mock server).
    pub client: HttpClient,
    /// Override API base URL (e.g. `mock_server.uri() + "/3"`).
    pub base_url: String,
}

impl TmdbProvider {
    /// Create a new `TmdbProvider` with the given TMDb API Read Access Token.
    ///
    /// The access token is sent as a `Bearer` token in the `Authorization`
    /// header on every request (per TMDb's recommended default auth method).
    ///
    /// A default HTTP client is constructed via [`build_http_client`].
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ProviderFailure`] if the HTTP client cannot
    /// be initialised (e.g. TLS backend failure).
    pub fn new(access_token: String) -> Result<Self, ProviderError> {
        let client = build_http_client()?;
        Ok(Self {
            client,
            access_token,
            #[cfg(test)]
            base_url: None,
        })
    }

    /// Create a `TmdbProvider` with a custom HTTP client (e.g. for tests).
    pub fn with_client(access_token: String, client: HttpClient) -> Self {
        Self {
            client,
            access_token,
            #[cfg(test)]
            base_url: None,
        }
    }

    /// Create a `TmdbProvider` pointed at a mock server URL — test only.
    #[cfg(test)]
    pub fn with_mock_base(config: MockBaseConfig) -> Self {
        Self {
            client: config.client,
            access_token: config.access_token,
            base_url: Some(config.base_url),
        }
    }

    // -- internal helpers ---------------------------------------------------

    /// Return the API base URL, honouring any test override.
    fn api_base(&self) -> &str {
        // cfg(test) is a compile-time constant, so the dead branch is
        // eliminated by the optimiser in release builds.
        #[cfg(test)]
        if let Some(ref url) = self.base_url {
            return url;
        }
        TMDB_API_BASE
    }

    /// Build a full API URL for the given path (e.g. `"search/movie"`).
    fn api_url(&self, path: &str) -> String {
        format!("{}/{}", self.api_base(), path)
    }

    /// Build the `Authorization` header value.
    fn auth_header(&self) -> String {
        format!("Bearer {}", self.access_token)
    }

    /// Build a full poster URL from a relative poster path.
    fn poster_url(relative: Option<&str>) -> Option<String> {
        relative.map(|p| format!("{TMDB_IMAGE_BASE}{p}"))
    }

    /// Pick the certification to store from release-dates results: prefer the
    /// US entry's certifications, but if it has none (rare TMDb data anomaly),
    /// fall back to scanning every entry in order.
    ///
    /// US-first is a convention, not a rating-system normalization — MAR-023
    /// stores whatever the provider returns verbatim.
    fn pick_certification(results: &[TmdbReleaseDatesResult]) -> Option<String> {
        let us_first = results
            .iter()
            .find(|r| r.iso_3166_1.as_deref() == Some("US"));

        us_first
            .into_iter()
            .chain(results.iter())
            .find_map(|r| r.release_dates.iter().find_map(|d| d.certification.clone()))
            .filter(|s| !s.trim().is_empty())
    }

    /// Pick the TV content rating to store: prefer the US entry's rating, but
    /// if it has none, fall back to every entry in order. Same convention as
    /// [`Self::pick_certification`].
    fn pick_tv_rating(results: &[TmdbContentRatingEntry]) -> Option<String> {
        let us_first = results
            .iter()
            .find(|r| r.iso_3166_1.as_deref() == Some("US"));

        us_first
            .into_iter()
            .chain(results.iter())
            .find_map(|r| r.rating.clone())
            .filter(|s| !s.trim().is_empty())
    }

    /// Fetch the movie's content rating from the release-dates endpoint.
    ///
    /// Lenient: any failure yields `None` — a missing/errored release-dates
    /// response must not fail the whole details fetch.
    async fn fetch_movie_content_rating(&self, release_dates_path: &str) -> Option<String> {
        let body: TmdbReleaseDatesResponse = self.get_json(release_dates_path, &[]).await.ok()?;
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
impl MetadataProvider for TmdbProvider {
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

        let body: TmdbSearchResponse = self
            .get_json(endpoint, &[("query", query), ("language", "en-US")])
            .await?;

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
        // Parse the provider_id to determine the type and numeric TMDb ID.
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
                let details_path = format!("movie/{tmdb_id}");
                let rating_path = format!("movie/{tmdb_id}/release_dates");
                let (detail, content_rating): (
                    Result<TmdbMovieDetail, ProviderError>,
                    Option<String>,
                ) = tokio::join!(
                    self.get_json(&details_path, &[("language", "en-US")]),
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
                })
            }
            ProviderMediaType::Tv => {
                // Fire the details and content-ratings requests concurrently —
                // same reasoning as the movie branch above.
                let details_path = format!("tv/{tmdb_id}");
                let rating_path = format!("tv/{tmdb_id}/content_ratings");
                let (detail, content_rating): (
                    Result<TmdbTvDetail, ProviderError>,
                    Option<String>,
                ) = tokio::join!(
                    self.get_json(&details_path, &[("language", "en-US")]),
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
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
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
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .expect("test client should build");
        let base = format!("{}/3", server.uri());
        let provider = TmdbProvider::with_mock_base(MockBaseConfig {
            access_token: "test-token".into(),
            client,
            base_url: base,
        });
        (server, provider)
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

        let trait_obj: Box<dyn MetadataProvider> = Box::new(provider);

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

        let trait_obj: Box<dyn MetadataProvider> = Box::new(provider);

        let meta = trait_obj
            .fetch_details("tmdb-movie-27205")
            .await
            .expect("fetch_details through trait object should succeed");

        assert_eq!(meta.title, "Example Title");
        assert_eq!(meta.year, Some(2010));
    }
}
