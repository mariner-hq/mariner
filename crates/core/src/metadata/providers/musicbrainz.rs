//! MusicBrainz metadata provider.
//!
//! Implements [`MatchProvider`] against the MusicBrainz API v2.
//!
//! # Authentication
//!
//! MusicBrainz requires **no API key** — it is an open-access API. However, it
//! strictly requires a descriptive `User-Agent` header on every request so the
//! MusicBrainz team can contact the application maintainer if needed, and
//! enforces a **1 request per second** rate limit per source IP address.
//!
//! Source (rate limiting): <https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting>
//! Source (API overview):  <https://musicbrainz.org/doc/MusicBrainz_API>
//!
//! # Rate limiting
//!
//! A simple sequential delay enforces at most one request per second. If two
//! calls arrive concurrently they are serialised by a `Mutex`, and the second
//! waits until at least one second has elapsed since the first completed.
//!
//! # User-Agent
//!
//! Every request carries the header:
//! `Mariner/0.1.0 ( https://github.com/mariner-hq/mariner )`
//!
//! This overrides the generic `Mariner/0.1.0` that [`build_http_client`] sets,
//! because MusicBrainz's policy requires a contact URL so the team can reach
//! the maintainer if the application misbehaves.
//!
//! # Endpoints used
//!
//! | Operation | Endpoint |
//! |---|---|
//! | Search release-groups (albums) | `GET /ws/2/release-group?query={query}&fmt=json` |
//! | Release-group details | `GET /ws/2/release-group/{mbid}?fmt=json&inc=artist-credits+ratings` |

use async_trait::async_trait;
use reqwest::StatusCode;
use serde::Deserialize;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

use crate::metadata::error::ProviderError;
use crate::metadata::http_client::{build_http_client, HttpClient};
use crate::metadata::traits::{MatchProvider, RateLimit};
use crate::metadata::types::{
    ProviderArtistCredit, ProviderGenre, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
};
use crate::models::LibraryType;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Base URL for the MusicBrainz API v2.
const MB_API_BASE: &str = "https://musicbrainz.org/ws/2";

/// User-Agent header value required by MusicBrainz policy.
///
/// Format: `Application name/<version> ( contact-url )`
/// Source: <https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting>
const MB_USER_AGENT: &str = "Mariner/0.1.0 ( https://github.com/mariner-hq/mariner )";

/// Minimum interval between requests (1 request per second).
const REQUEST_INTERVAL: Duration = Duration::from_secs(1);

/// Prefix for music-type provider IDs stored internally.
///
/// Example: `mb-music-12a6363a-213c-3d21-aa59-8b2f0e7227b6` represents a
/// MusicBrainz release-group (album) MBID.
const PROVIDER_ID_MUSIC_PREFIX: &str = "mb-music-";

// ---------------------------------------------------------------------------
// MusicBrainz response types
// ---------------------------------------------------------------------------

/// Response from `GET /ws/2/release-group?query=...&fmt=json`.
#[derive(Debug, Deserialize)]
struct MbSearchResponse {
    #[serde(rename = "release-groups", default)]
    release_groups: Vec<MbReleaseGroupResult>,
}

/// A single release-group result from a search.
#[derive(Debug, Deserialize)]
struct MbReleaseGroupResult {
    /// MusicBrainz ID (UUID).
    id: String,
    /// Release-group title (album name).
    #[serde(default)]
    title: Option<String>,
    /// Date of first release in this group — may be a full ISO date
    /// (`"1991-09-24"`) or just a year (`"2006"`).
    #[serde(rename = "first-release-date", default)]
    first_release_date: Option<String>,
    /// The primary type: "Album", "Single", "EP", "Broadcast", "Other".
    #[serde(rename = "primary-type", default)]
    #[allow(dead_code)]
    primary_type: Option<String>,
    /// Artist credits (at least one entry for well-formed data).
    #[serde(rename = "artist-credit", default)]
    artist_credit: Vec<MbArtistCredit>,
}

/// Artist credit entry within a release-group.
#[derive(Debug, Deserialize)]
struct MbArtistCredit {
    /// The display name of the artist on this credit.
    #[serde(default)]
    name: Option<String>,
}

/// Detail response from `GET /ws/2/release-group/{mbid}?fmt=json&inc=artist-credits+ratings`.
#[derive(Debug, Deserialize)]
struct MbReleaseGroupDetail {
    /// MusicBrainz ID (UUID).
    #[allow(dead_code)]
    id: String,
    /// Release-group title (album name).
    #[serde(default)]
    title: Option<String>,
    /// Date of first release — may be a full date or just a year.
    #[serde(rename = "first-release-date", default)]
    first_release_date: Option<String>,
    /// The primary type: "Album", "Single", "EP", etc.
    #[serde(rename = "primary-type", default)]
    #[allow(dead_code)]
    primary_type: Option<String>,
    /// Artist credits.
    #[serde(rename = "artist-credit", default)]
    artist_credit: Vec<MbArtistCredit>,
    /// User ratings (if any).
    #[serde(default)]
    rating: Option<MbRating>,
    /// User-contributed tags (freeform genre labels).
    #[serde(default)]
    tags: Vec<MbTag>,
}

/// Rating information from a release-group detail.
#[derive(Debug, Deserialize)]
struct MbRating {
    /// Average rating value (0–5 scale), may be null if no votes.
    #[serde(default)]
    value: Option<f64>,
    /// Number of votes the rating is based on.
    #[serde(rename = "votes-count", default)]
    votes_count: Option<i32>,
}

/// A tag on a MusicBrainz entity (user-contributed freeform labels).
#[derive(Debug, Deserialize)]
struct MbTag {
    /// Tag display name (e.g. "rock", "electronic").
    #[serde(default)]
    name: Option<String>,
}

// ---------------------------------------------------------------------------
// MusicBrainzProvider
// ---------------------------------------------------------------------------

/// A metadata provider that queries the MusicBrainz API v2 for music metadata.
///
/// # Authentication
///
/// MusicBrainz is an open-access API requiring **no API key**. However, it
/// mandates a descriptive `User-Agent` header (set automatically) and enforces
/// a 1-request-per-second rate limit (paced automatically).
///
/// # Example
///
/// ```rust,ignore
/// use mariner_core::metadata::MusicBrainzProvider;
/// use mariner_core::metadata::MetadataProvider;
///
/// let provider = MusicBrainzProvider::new()?;
/// let results = provider.search("Nevermind", &LibraryType::Music).await?;
/// ```
pub struct MusicBrainzProvider {
    /// The shared HTTP client used for all requests.
    client: HttpClient,
    /// Timestamp of the most recent request, used to enforce the rate limit.
    last_request: Mutex<Option<Instant>>,
    /// Override API base URL — used in tests with a mock server.
    #[cfg(test)]
    base_url: Option<String>,
}

impl MusicBrainzProvider {
    /// Create a new `MusicBrainzProvider`.
    ///
    /// No API key is needed — MusicBrainz is an open-access API. A descriptive
    /// `User-Agent` header (required by MusicBrainz policy) and rate-limit
    /// pacing (1 req/s) are configured automatically.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ProviderFailure`] if the HTTP client cannot
    /// be initialised (e.g. TLS backend failure).
    pub fn new() -> Result<Self, ProviderError> {
        let client = build_http_client()?;
        Ok(Self {
            client,
            last_request: Mutex::new(None),
            #[cfg(test)]
            base_url: None,
        })
    }

    /// Create a `MusicBrainzProvider` with a custom HTTP client (e.g. for tests).
    pub fn with_client(client: HttpClient) -> Self {
        Self {
            client,
            last_request: Mutex::new(None),
            #[cfg(test)]
            base_url: None,
        }
    }

    /// Create a `MusicBrainzProvider` pointed at a mock server URL — test only.
    #[cfg(test)]
    pub fn with_mock_base(client: HttpClient, base_url: String) -> Self {
        Self {
            client,
            last_request: Mutex::new(None),
            base_url: Some(base_url),
        }
    }

    // -- internal helpers ---------------------------------------------------

    /// Return the API base URL, honouring any test override.
    fn api_base(&self) -> &str {
        #[cfg(test)]
        if let Some(ref url) = self.base_url {
            return url;
        }
        MB_API_BASE
    }

    /// Build the base API URL for the given path (e.g. `"release-group"`).
    fn api_url(&self, path: &str) -> String {
        format!("{}/{}", self.api_base(), path)
    }

    /// Enforce the 1-request-per-second rate limit by sleeping if needed.
    ///
    /// Holds a [`tokio::sync::Mutex`] across the entire read-sleep-write
    /// sequence so that concurrent callers are truly serialised — the second
    /// caller cannot even compute its wait time until the first has finished
    /// sleeping and recorded its own timestamp.
    async fn pace_request(&self) {
        let mut guard = self.last_request.lock().await;

        if let Some(last) = *guard {
            let elapsed = last.elapsed();
            if elapsed < REQUEST_INTERVAL {
                let wait = REQUEST_INTERVAL - elapsed;
                tokio::time::sleep(wait).await;
            }
        }

        *guard = Some(Instant::now());
    }

    /// Send a GET request to MusicBrainz with proper headers and rate limiting,
    /// and deserialize the JSON response.
    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ProviderError> {
        self.pace_request().await;

        let url = self.api_url(path);

        let response = self
            .client
            .get(&url)
            .header("User-Agent", MB_USER_AGENT)
            .header("Accept", "application/json")
            .query(query)
            .send()
            .await
            .map_err(|e| ProviderError::ProviderFailure(format!("HTTP request failed: {e}")))?;

        let status = response.status();

        // MusicBrainz returns 503 for rate limiting or server overload.
        if status == StatusCode::SERVICE_UNAVAILABLE {
            return Err(ProviderError::RateLimited(
                "MusicBrainz rate limit exceeded or server overloaded".to_string(),
            ));
        }

        if status == StatusCode::NOT_FOUND {
            return Err(ProviderError::NotFound(format!(
                "MusicBrainz returned 404 for {path}"
            )));
        }

        if !status.is_success() {
            return Err(ProviderError::ProviderFailure(format!(
                "MusicBrainz returned HTTP {status}"
            )));
        }

        response.json().await.map_err(|e| {
            ProviderError::ProviderFailure(format!("failed to parse MusicBrainz response: {e}"))
        })
    }

    /// Build the display title for a release-group, optionally including the
    /// artist name for disambiguation (e.g. `"Nevermind — Nirvana"`).
    fn build_title(title: &str, artist_credit: &[MbArtistCredit]) -> String {
        if let Some(artist) = artist_credit
            .first()
            .and_then(|a| a.name.as_deref())
            .filter(|n| !n.is_empty())
        {
            format!("{title} — {artist}")
        } else {
            title.to_string()
        }
    }

    /// Extract a year from a `first-release-date` string. The date may be a
    /// full ISO date (`"1991-09-24"`) or just a year (`"2006"`).
    fn parse_year(date: Option<&str>) -> Option<i64> {
        date.and_then(|d| d.split('-').next())
            .and_then(|y| y.parse::<i64>().ok())
    }
}

// ---------------------------------------------------------------------------
// Trait implementation
// ---------------------------------------------------------------------------

#[async_trait]
impl MatchProvider for MusicBrainzProvider {
    fn name(&self) -> &'static str {
        "musicbrainz"
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        Some(RateLimit {
            requests: 1,
            window: Duration::from_secs(1),
            source: "MusicBrainz API docs § Rate Limiting — 1 req/s per IP (hard)",
        })
    }

    async fn search(
        &self,
        query: &str,
        media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        if *media_type != LibraryType::Music {
            return Err(ProviderError::ProviderFailure(format!(
                "MusicBrainz search does not support media type: {media_type:?} \
                 (only Music is supported)"
            )));
        }

        // Search release-groups (albums) — the closest analogue to a "movie"
        // or "TV show" in the music domain.
        let response: MbSearchResponse = self
            .get_json("release-group", &[("query", query), ("limit", "25")])
            .await?;

        let results: Vec<ProviderSearchResult> = response
            .release_groups
            .into_iter()
            .map(|rg| {
                let title =
                    Self::build_title(rg.title.as_deref().unwrap_or_default(), &rg.artist_credit);
                let year = Self::parse_year(rg.first_release_date.as_deref());

                ProviderSearchResult {
                    provider_id: format!("{}{}", PROVIDER_ID_MUSIC_PREFIX, rg.id),
                    title,
                    year,
                    media_type: ProviderMediaType::Music,
                }
            })
            .collect();

        if results.is_empty() {
            return Err(ProviderError::NotFound(query.to_string()));
        }

        Ok(results)
    }

    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        // Parse the provider_id to extract the MusicBrainz UUID.
        let mbid = provider_id
            .strip_prefix(PROVIDER_ID_MUSIC_PREFIX)
            .ok_or_else(|| ProviderError::NotFound(provider_id.to_string()))?;

        if mbid.is_empty() {
            return Err(ProviderError::NotFound(provider_id.to_string()));
        }

        let detail: MbReleaseGroupDetail = self
            .get_json(
                &format!("release-group/{mbid}"),
                &[("inc", "artist-credits+ratings+tags")],
            )
            .await
            .map_err(|e| match e {
                ProviderError::NotFound(_) => ProviderError::NotFound(provider_id.to_string()),
                other => other,
            })?;

        let title = Self::build_title(
            detail.title.as_deref().unwrap_or_default(),
            &detail.artist_credit,
        );
        let year = Self::parse_year(detail.first_release_date.as_deref());

        let (vote_average, vote_count) = match detail.rating {
            Some(ref r) => (r.value, r.votes_count.map(|v| v as i64)),
            None => (None, None),
        };

        let artist_credits: Vec<ProviderArtistCredit> = detail
            .artist_credit
            .iter()
            .filter_map(|a| {
                a.name.as_ref().map(|name| ProviderArtistCredit {
                    provider_id: None,
                    name: name.clone(),
                    sort_name: None,
                })
            })
            .collect();

        let genres: Vec<ProviderGenre> = detail
            .tags
            .into_iter()
            .filter_map(|t| {
                t.name.map(|name| ProviderGenre {
                    provider_id: None,
                    name,
                })
            })
            .collect();

        Ok(ProviderMetadata {
            provider_id: provider_id.to_string(),
            title,
            year,
            media_type: ProviderMediaType::Music,
            runtime: None,
            overview: None,
            poster_url: None,
            provider: "musicbrainz".to_string(),
            release_date: detail.first_release_date,
            vote_average,
            vote_count,
            content_rating: None,
            genres,
            cast: vec![],
            crew: vec![],
            seasons: vec![],
            artist_credits,
        })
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

    /// Canned search response matching musicbrainz.org's JSON shape for a
    /// release-group search.
    fn search_body() -> serde_json::Value {
        serde_json::json!({
            "created": "2026-07-27T19:00:00.000Z",
            "count": 2,
            "offset": 0,
            "release-groups": [
                {
                    "id": "1b3c3f8c-3e3a-4b0a-8f3a-3b3c3f8c3e3a",
                    "score": 100,
                    "title": "Nevermind",
                    "first-release-date": "1991-09-24",
                    "primary-type": "Album",
                    "artist-credit": [
                        {
                            "name": "Nirvana",
                            "artist": {
                                "id": "5b11f4ce-a62d-471e-81fc-a69a8278c7da",
                                "name": "Nirvana"
                            }
                        }
                    ]
                },
                {
                    "id": "2c4d4f9d-4f4b-5b1b-9f4b-4c4d4f9d4f4b",
                    "score": 90,
                    "title": "In Utero",
                    "first-release-date": "1993-09-21",
                    "primary-type": "Album",
                    "artist-credit": [
                        {
                            "name": "Nirvana",
                            "artist": {
                                "id": "5b11f4ce-a62d-471e-81fc-a69a8278c7da",
                                "name": "Nirvana"
                            }
                        }
                    ]
                }
            ]
        })
    }

    /// Canned empty search response.
    fn empty_search_body() -> serde_json::Value {
        serde_json::json!({
            "created": "2026-07-27T19:00:00.000Z",
            "count": 0,
            "offset": 0,
            "release-groups": []
        })
    }

    /// Canned release-group detail response.
    fn detail_body() -> serde_json::Value {
        serde_json::json!({
            "id": "1b3c3f8c-3e3a-4b0a-8f3a-3b3c3f8c3e3a",
            "title": "Nevermind",
            "first-release-date": "1991-09-24",
            "primary-type": "Album",
            "artist-credit": [
                {
                    "name": "Nirvana",
                    "artist": {
                        "id": "5b11f4ce-a62d-471e-81fc-a69a8278c7da",
                        "name": "Nirvana"
                    }
                }
            ],
            "rating": {
                "value": 4.5,
                "votes-count": 1234
            }
        })
    }

    /// Canned release-group detail response with no rating.
    fn detail_no_rating_body() -> serde_json::Value {
        serde_json::json!({
            "id": "1b3c3f8c-3e3a-4b0a-8f3a-3b3c3f8c3e3a",
            "title": "Nevermind",
            "first-release-date": "1991-09-24",
            "primary-type": "Album",
            "artist-credit": [
                {
                    "name": "Nirvana",
                    "artist": {
                        "id": "5b11f4ce-a62d-471e-81fc-a69a8278c7da",
                        "name": "Nirvana"
                    }
                }
            ]
        })
    }

    // -- mock server helpers ------------------------------------------------

    /// Set up a mock server with a search endpoint and return the provider.
    async fn mock_setup(body: serde_json::Value) -> (MockServer, MusicBrainzProvider) {
        let mock_server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/release-group".to_string()))
            .and(header("User-Agent", MB_USER_AGENT))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(body)
                    .set_delay(Duration::from_millis(10)),
            )
            .mount(&mock_server)
            .await;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("build test client");

        let provider = MusicBrainzProvider::with_mock_base(client, mock_server.uri());

        (mock_server, provider)
    }

    /// Set up a mock server with a detail endpoint and return the provider.
    async fn mock_setup_detail(body: serde_json::Value) -> (MockServer, MusicBrainzProvider) {
        let mock_server = MockServer::start().await;

        // Match any release-group detail URL.
        Mock::given(method("GET"))
            .and(path(
                "/release-group/1b3c3f8c-3e3a-4b0a-8f3a-3b3c3f8c3e3a".to_string(),
            ))
            .and(header("User-Agent", MB_USER_AGENT))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(body)
                    .set_delay(Duration::from_millis(10)),
            )
            .mount(&mock_server)
            .await;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("build test client");

        let provider = MusicBrainzProvider::with_mock_base(client, mock_server.uri());

        (mock_server, provider)
    }

    // -- tests --------------------------------------------------------------

    #[tokio::test]
    async fn mb_search_returns_expected_results() {
        let (_server, provider) = mock_setup(search_body()).await;

        let results = provider
            .search("nevermind", &LibraryType::Music)
            .await
            .expect("search should succeed");

        assert_eq!(results.len(), 2);

        // First result: "Nevermind — Nirvana"
        assert_eq!(results[0].title, "Nevermind — Nirvana");
        assert_eq!(results[0].year, Some(1991));
        assert!(results[0].provider_id.starts_with(PROVIDER_ID_MUSIC_PREFIX));
        assert_eq!(results[0].media_type, ProviderMediaType::Music);

        // Second result: "In Utero — Nirvana"
        assert_eq!(results[1].title, "In Utero — Nirvana");
        assert_eq!(results[1].year, Some(1993));
    }

    #[tokio::test]
    async fn mb_search_empty_results_for_unknown_query() {
        let (_server, provider) = mock_setup(empty_search_body()).await;

        let err = provider
            .search("xyznonexistent", &LibraryType::Music)
            .await
            .expect_err("should return an error");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg == "xyznonexistent"),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn mb_search_rejects_non_music_library_type() {
        let (_server, provider) = mock_setup(search_body()).await;

        let err = provider
            .search("nevermind", &LibraryType::Movie)
            .await
            .expect_err("should reject non-music types");

        assert!(
            matches!(&err, ProviderError::ProviderFailure(msg) if msg.contains("does not support")),
            "expected ProviderFailure, got {err:?}"
        );
    }

    #[tokio::test]
    async fn mb_search_returns_rate_limited_for_503() {
        let mock_server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/release-group".to_string()))
            .respond_with(ResponseTemplate::new(503))
            .mount(&mock_server)
            .await;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("build test client");

        let provider = MusicBrainzProvider::with_mock_base(client, mock_server.uri());

        let err = provider
            .search("nevermind", &LibraryType::Music)
            .await
            .expect_err("should return rate limit error");

        assert!(
            matches!(&err, ProviderError::RateLimited(msg) if msg.contains("rate limit")),
            "expected RateLimited, got {err:?}"
        );
    }

    #[tokio::test]
    async fn mb_search_returns_not_found_for_404() {
        let mock_server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/release-group".to_string()))
            .respond_with(ResponseTemplate::new(404))
            .mount(&mock_server)
            .await;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("build test client");

        let provider = MusicBrainzProvider::with_mock_base(client, mock_server.uri());

        let err = provider
            .search("nevermind", &LibraryType::Music)
            .await
            .expect_err("should return not found");

        assert!(
            matches!(&err, ProviderError::NotFound(msg) if msg.contains("404")),
            "expected NotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn mb_search_malformed_response_does_not_panic() {
        let mock_server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/release-group".to_string()))
            .respond_with(ResponseTemplate::new(200).set_body_string("this is not valid json"))
            .mount(&mock_server)
            .await;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("build test client");

        let provider = MusicBrainzProvider::with_mock_base(client, mock_server.uri());

        let err = provider
            .search("nevermind", &LibraryType::Music)
            .await
            .expect_err("should produce an error, not a panic");

        assert!(
            matches!(&err, ProviderError::ProviderFailure(msg) if msg.contains("failed to parse")),
            "expected parse failure, got {err:?}"
        );
    }

    #[tokio::test]
    async fn mb_fetch_details_returns_full_metadata() {
        let (_server, provider) = mock_setup_detail(detail_body()).await;

        let provider_id = format!(
            "{}1b3c3f8c-3e3a-4b0a-8f3a-3b3c3f8c3e3a",
            PROVIDER_ID_MUSIC_PREFIX
        );

        let metadata = provider
            .fetch_details(&provider_id)
            .await
            .expect("fetch_details should succeed");

        assert_eq!(metadata.title, "Nevermind — Nirvana");
        assert_eq!(metadata.year, Some(1991));
        assert_eq!(metadata.media_type, ProviderMediaType::Music);
        assert_eq!(metadata.provider, "musicbrainz");
        assert_eq!(metadata.provider_id, provider_id);
        assert_eq!(metadata.runtime, None);
        assert_eq!(metadata.overview, None);
        assert_eq!(metadata.poster_url, None);
        assert_eq!(metadata.release_date.as_deref(), Some("1991-09-24"));
        assert_eq!(metadata.vote_average, Some(4.5));
        assert_eq!(metadata.vote_count, Some(1234));
    }

    #[tokio::test]
    async fn mb_fetch_details_without_rating_returns_none() {
        let (_server, provider) = mock_setup_detail(detail_no_rating_body()).await;

        let provider_id = format!(
            "{}1b3c3f8c-3e3a-4b0a-8f3a-3b3c3f8c3e3a",
            PROVIDER_ID_MUSIC_PREFIX
        );

        let metadata = provider
            .fetch_details(&provider_id)
            .await
            .expect("fetch_details should succeed");

        assert_eq!(metadata.vote_average, None);
        assert_eq!(metadata.vote_count, None);
    }

    #[tokio::test]
    async fn mb_fetch_details_returns_not_found_for_unknown_id() {
        let mock_server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/release-group/00000000-0000-0000-0000-000000000000"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&mock_server)
            .await;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("build test client");

        let provider = MusicBrainzProvider::with_mock_base(client, mock_server.uri());

        let provider_id = format!(
            "{}00000000-0000-0000-0000-000000000000",
            PROVIDER_ID_MUSIC_PREFIX
        );

        let err = provider
            .fetch_details(&provider_id)
            .await
            .expect_err("should return not found");

        assert!(
            matches!(&err, ProviderError::NotFound(id) if id == &provider_id),
            "expected NotFound with provider_id, got {err:?}"
        );
    }

    #[tokio::test]
    async fn mb_fetch_details_returns_not_found_for_malformed_provider_id() {
        let (_server, provider) = mock_setup_detail(detail_body()).await;

        let err = provider
            .fetch_details("not-a-valid-prefix-xyz")
            .await
            .expect_err("should return not found");

        assert!(
            matches!(&err, ProviderError::NotFound(id) if id == "not-a-valid-prefix-xyz"),
            "expected NotFound with original id, got {err:?}"
        );
    }

    #[tokio::test]
    async fn mb_user_agent_header_is_sent_on_every_request() {
        // The `mock_setup` helper already includes a wiremock matcher for the
        // exact User-Agent header.  If this test succeeds, the header was sent.
        // We use a dedicated mock here with an explicit `expect` to make the
        // assertion unambiguous.
        let mock_server = MockServer::start().await;

        let mock_guard = Mock::given(method("GET"))
            .and(path("/release-group".to_string()))
            .and(query_param("query", "nevermind"))
            .and(header("User-Agent", MB_USER_AGENT))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(empty_search_body())
                    .set_delay(Duration::from_millis(10)),
            )
            .expect(1..)
            .mount_as_scoped(&mock_server)
            .await;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("build test client");

        let provider = MusicBrainzProvider::with_mock_base(client, mock_server.uri());

        // Make a request — the response is an empty search (which the provider
        // will convert to NotFound), but that's fine: what matters is the mock
        // received the request with the correct User-Agent.
        let _ = provider.search("nevermind", &LibraryType::Music).await;

        // wiremock verifies `.expect(1..)` during drop — if the mock wasn't
        // matched, it will panic.  Dropping the guard here confirms the header.
        drop(mock_guard);
    }

    #[tokio::test]
    async fn mb_search_through_trait_object_works() {
        let (_server, provider) = mock_setup(search_body()).await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let results = trait_obj
            .search("nevermind", &LibraryType::Music)
            .await
            .expect("search through trait object should succeed");

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Nevermind — Nirvana");
    }

    #[tokio::test]
    async fn mb_concurrent_requests_are_paced_one_second_apart() {
        let (_server, provider) = mock_setup(search_body()).await;
        let provider = std::sync::Arc::new(provider);

        let start = Instant::now();

        let p1 = provider.clone();
        let p2 = provider.clone();

        let (r1, r2) = tokio::join!(
            tokio::spawn(async move { p1.search("nevermind", &LibraryType::Music).await }),
            tokio::spawn(async move { p2.search("nevermind", &LibraryType::Music).await }),
        );

        let elapsed = start.elapsed();

        r1.unwrap().expect("first search should succeed");
        r2.unwrap().expect("second search should succeed");

        assert!(
            elapsed >= Duration::from_millis(900),
            "two concurrent requests should be spaced ~1s apart, but only {elapsed:.2?} elapsed"
        );
    }

    #[tokio::test]
    async fn mb_fetch_details_through_trait_object_works() {
        let (_server, provider) = mock_setup_detail(detail_body()).await;

        let trait_obj: Box<dyn MatchProvider> = Box::new(provider);

        let provider_id = format!(
            "{}1b3c3f8c-3e3a-4b0a-8f3a-3b3c3f8c3e3a",
            PROVIDER_ID_MUSIC_PREFIX
        );

        let metadata = trait_obj
            .fetch_details(&provider_id)
            .await
            .expect("fetch_details through trait object should succeed");

        assert_eq!(metadata.title, "Nevermind — Nirvana");
    }
}
