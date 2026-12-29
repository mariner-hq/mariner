//! MusicBrainz metadata provider ([`MatchProvider`] over the API v2).
//!
//! No API key, but the policy requires a descriptive `User-Agent` with a
//! contact URL, and enforces a hard **1 request per second** per source IP. The
//! shared [`ProviderPacerRegistry`] limiter serializes concurrent callers.
//!
//! Source (rate limiting): <https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting>

use async_trait::async_trait;
use reqwest::StatusCode;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

use crate::error::ProviderError;
use crate::http_client::{HttpClient, build_http_client};
use crate::pacing::{ProviderPacerRegistry, RateLimiter};
use crate::traits::{MatchProvider, RateLimit};
use crate::types::{
    ProviderArtistCredit, ProviderGenre, ProviderMediaType, ProviderMetadata, ProviderSearchResult,
};
use mariner_types::LibraryType;

const MB_API_BASE: &str = "https://musicbrainz.org/ws/2";

/// The `User-Agent` MusicBrainz policy requires: `name/version (contact-url)`,
/// so the team can reach the maintainer. Overrides the generic client header.
/// Source: <https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting>
const MB_USER_AGENT: &str = "Mariner/0.1.0 ( https://github.com/mariner-hq/mariner )";

/// Prefix that scopes music ids, e.g. `mb-music-<release-group-mbid>`.
const PROVIDER_ID_MUSIC_PREFIX: &str = "mb-music-";

#[derive(Debug, Deserialize)]
struct MbSearchResponse {
    #[serde(rename = "release-groups", default)]
    release_groups: Vec<MbReleaseGroupResult>,
}

#[derive(Debug, Deserialize)]
struct MbReleaseGroupResult {
    id: String,
    #[serde(default)]
    title: Option<String>,
    /// May be a full ISO date (`"1991-09-24"`) or just a year (`"2006"`).
    #[serde(rename = "first-release-date", default)]
    first_release_date: Option<String>,
    #[serde(rename = "primary-type", default)]
    #[allow(dead_code)]
    primary_type: Option<String>,
    #[serde(rename = "artist-credit", default)]
    artist_credit: Vec<MbArtistCredit>,
}

#[derive(Debug, Deserialize)]
struct MbArtistCredit {
    #[serde(default)]
    name: Option<String>,
}

/// Detail response from `GET /ws/2/release-group/{mbid}?fmt=json&inc=artist-credits+ratings+genres`.
///
/// Source: <https://musicbrainz.org/doc/MusicBrainz_API> and
/// <https://musicbrainz.org/doc/Genre> (`inc=genres` returns curated genre
/// entries with an MBID, name, and vote count).
#[derive(Debug, Deserialize)]
struct MbReleaseGroupDetail {
    id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(rename = "first-release-date", default)]
    first_release_date: Option<String>,
    #[serde(rename = "primary-type", default)]
    #[allow(dead_code)]
    primary_type: Option<String>,
    #[serde(rename = "artist-credit", default)]
    artist_credit: Vec<MbArtistCredit>,
    #[serde(default)]
    rating: Option<MbRating>,
    /// Curated genre entries (`inc=genres`), with their MBIDs.
    #[serde(default)]
    genres: Vec<MbGenre>,
}

#[derive(Debug, Deserialize)]
struct MbRating {
    /// Average rating on a 0–5 scale; may be null if there are no votes.
    #[serde(default)]
    value: Option<f64>,
    #[serde(rename = "votes-count", default)]
    votes_count: Option<i32>,
}

#[derive(Debug, Deserialize)]
struct MbGenre {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

/// A metadata provider that queries the MusicBrainz API v2 for music metadata.
///
/// No API key is needed; the required `User-Agent` and the 1 req/s pacing are
/// handled automatically.
///
/// # Example
///
/// ```rust,ignore
/// use mariner_providers::{MusicBrainzProvider, ProviderPacerRegistry};
///
/// let pacers = ProviderPacerRegistry::new();
/// let provider = MusicBrainzProvider::new(&pacers)?;
/// let results = provider.search("Nevermind", &LibraryType::Music).await?;
/// ```
pub struct MusicBrainzProvider {
    client: HttpClient,
    /// Shared with the gateway through [`ProviderPacerRegistry`].
    pacer: Arc<RateLimiter>,
    /// Override API base URL — used in tests with a mock server.
    #[cfg(any(test, feature = "test-utils"))]
    base_url: Option<String>,
}

impl MusicBrainzProvider {
    fn rate_limit_config() -> RateLimit {
        RateLimit {
            requests: 1,
            window: Duration::from_secs(1),
            source: "MusicBrainz API docs § Rate Limiting — 1 req/s per IP (hard)",
        }
    }

    /// Create a provider with the required `User-Agent` and 1 req/s pacing.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ProviderFailure`] if the HTTP client cannot
    /// be initialised (e.g. TLS backend failure).
    pub fn new(pacers: &ProviderPacerRegistry) -> Result<Self, ProviderError> {
        let client = build_http_client()?;
        Ok(Self {
            client,
            pacer: pacers.register("musicbrainz", &Self::rate_limit_config()),
            #[cfg(any(test, feature = "test-utils"))]
            base_url: None,
        })
    }

    pub fn with_client(client: HttpClient, pacers: &ProviderPacerRegistry) -> Self {
        Self {
            client,
            pacer: pacers.register("musicbrainz", &Self::rate_limit_config()),
            #[cfg(any(test, feature = "test-utils"))]
            base_url: None,
        }
    }

    /// Create a `MusicBrainzProvider` pointed at a mock server URL — test only.
    #[cfg(any(test, feature = "test-utils"))]
    pub fn with_mock_base(
        client: HttpClient,
        base_url: String,
        pacers: &ProviderPacerRegistry,
    ) -> Self {
        Self {
            client,
            pacer: pacers.register("musicbrainz", &Self::rate_limit_config()),
            base_url: Some(base_url),
        }
    }

    fn api_base(&self) -> &str {
        #[cfg(any(test, feature = "test-utils"))]
        if let Some(ref url) = self.base_url {
            return url;
        }
        MB_API_BASE
    }

    fn api_url(&self, path: &str) -> String {
        format!("{}/{}", self.api_base(), path)
    }

    /// Send a GET request with the required headers and pacing, then deserialize.
    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ProviderError> {
        self.pacer.acquire().await;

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

    /// Build the display title, appending the artist for disambiguation
    /// (e.g. `"Nevermind — Nirvana"`).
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

    /// Extract a year from a `first-release-date` that may be a full ISO date
    /// (`"1991-09-24"`) or just a year (`"2006"`).
    fn parse_year(date: Option<&str>) -> Option<i64> {
        date.and_then(|d| d.split('-').next())
            .and_then(|y| y.parse::<i64>().ok())
    }
}

#[async_trait]
impl MatchProvider for MusicBrainzProvider {
    fn name(&self) -> &'static str {
        "musicbrainz"
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        Some(Self::rate_limit_config())
    }

    fn self_paced(&self) -> bool {
        true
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

        // Release-groups (albums) are the music analogue of a movie/TV show.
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
                    poster_url: None,
                }
            })
            .collect();

        if results.is_empty() {
            return Err(ProviderError::NotFound(query.to_string()));
        }

        Ok(results)
    }

    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        let mbid = provider_id
            .strip_prefix(PROVIDER_ID_MUSIC_PREFIX)
            .ok_or_else(|| ProviderError::NotFound(provider_id.to_string()))?;

        if mbid.is_empty() {
            return Err(ProviderError::NotFound(provider_id.to_string()));
        }

        let detail: MbReleaseGroupDetail = self
            .get_json(
                &format!("release-group/{mbid}"),
                &[("inc", "artist-credits+ratings+genres")],
            )
            .await
            .map_err(|e| match e {
                ProviderError::NotFound(_) => ProviderError::NotFound(provider_id.to_string()),
                other => other,
            })?;

        // https://musicbrainz.org/doc/MusicBrainz_API/Examples#Release_Group
        if detail.id != mbid {
            return Err(ProviderError::ProviderFailure(
                "mismatched release group id".into(),
            ));
        }
        let title = detail
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| ProviderError::ProviderFailure("missing release group title".into()))?;
        let title = Self::build_title(title, &detail.artist_credit);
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
            .genres
            .into_iter()
            .filter_map(|g| {
                g.name.map(|name| ProviderGenre {
                    provider_id: g.id,
                    name,
                    remote_ids: vec![],
                    canonical_key: None,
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
            ..Default::default()
        })
    }

    fn canonical_provider_id(&self, id: &str, _library_type: &LibraryType) -> String {
        if id.starts_with(PROVIDER_ID_MUSIC_PREFIX) {
            return id.to_owned();
        }
        format!("{PROVIDER_ID_MUSIC_PREFIX}{id}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// Mirrors musicbrainz.org's JSON shape for a release-group search.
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

    fn empty_search_body() -> serde_json::Value {
        serde_json::json!({
            "created": "2026-07-27T19:00:00.000Z",
            "count": 0,
            "offset": 0,
            "release-groups": []
        })
    }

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
            },
            "genres": [
                {
                    "id": "0f7b6f0f-9e3f-4c74-9f3a-2c1a1b7d9f10",
                    "name": "Alternative Rock",
                    "count": 8
                }
            ]
        })
    }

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

    /// Mock server with a search endpoint, plus the provider pointed at it.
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

        let client = crate::http_client::build_test_http_client();

        let provider = MusicBrainzProvider::with_mock_base(
            client,
            mock_server.uri(),
            &ProviderPacerRegistry::new(),
        );

        (mock_server, provider)
    }

    /// Mock server with a detail endpoint, plus the provider pointed at it.
    async fn mock_setup_detail(body: serde_json::Value) -> (MockServer, MusicBrainzProvider) {
        let mock_server = MockServer::start().await;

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

        let client = crate::http_client::build_test_http_client();

        let provider = MusicBrainzProvider::with_mock_base(
            client,
            mock_server.uri(),
            &ProviderPacerRegistry::new(),
        );

        (mock_server, provider)
    }

    #[tokio::test]
    async fn mb_shares_registry_pacer_with_gateway() {
        let pacers = ProviderPacerRegistry::new();
        let provider = MusicBrainzProvider::with_mock_base(
            crate::http_client::build_test_http_client(),
            "http://127.0.0.1:1".into(),
            &pacers,
        );
        let provider_pacer = provider.pacer.clone();
        let gateway = crate::Gateway::new()
            .with_pacer_registry(pacers)
            .with_match_providers(LibraryType::Music, vec![Arc::new(provider)]);
        let gateway_pacer = gateway
            .pacer_for("musicbrainz")
            .expect("gateway pacer registered");
        assert!(
            Arc::ptr_eq(&provider_pacer, &gateway_pacer),
            "gateway and MusicBrainz requests must share one limiter"
        );
    }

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

        let client = crate::http_client::build_test_http_client();

        let provider = MusicBrainzProvider::with_mock_base(
            client,
            mock_server.uri(),
            &ProviderPacerRegistry::new(),
        );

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

        let client = crate::http_client::build_test_http_client();

        let provider = MusicBrainzProvider::with_mock_base(
            client,
            mock_server.uri(),
            &ProviderPacerRegistry::new(),
        );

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

        let client = crate::http_client::build_test_http_client();

        let provider = MusicBrainzProvider::with_mock_base(
            client,
            mock_server.uri(),
            &ProviderPacerRegistry::new(),
        );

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
        assert_eq!(metadata.genres.len(), 1);
        assert_eq!(metadata.genres[0].name, "Alternative Rock");
        assert_eq!(
            metadata.genres[0].provider_id.as_deref(),
            Some("0f7b6f0f-9e3f-4c74-9f3a-2c1a1b7d9f10")
        );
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

        let client = crate::http_client::build_test_http_client();

        let provider = MusicBrainzProvider::with_mock_base(
            client,
            mock_server.uri(),
            &ProviderPacerRegistry::new(),
        );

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
        // A scoped mock with `.expect(1..)` makes the User-Agent assertion
        // unambiguous — the matcher only fires when the header is sent.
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

        let client = crate::http_client::build_test_http_client();

        let provider = MusicBrainzProvider::with_mock_base(
            client,
            mock_server.uri(),
            &ProviderPacerRegistry::new(),
        );

        // The empty result becomes NotFound; only the matcher matters here.
        let _ = provider.search("nevermind", &LibraryType::Music).await;

        // wiremock verifies `.expect(1..)` on drop, so this panics if unmatched.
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
