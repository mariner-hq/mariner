//! iTunes Search API — keyless music match provider.
//!
//! Implements [`MatchProvider`] against the Apple iTunes Search API.
//!
//! # Endpoints
//!
//! | Operation | Endpoint |
//! |---|---|
//! | Search | `GET /search?term={query}&media=music&entity=album&limit=10&country=US` |
//! | Lookup | `GET /lookup?id={id}&entity=album&country=US` |
//!
//! # Rate limiting
//!
//! Apple documents "approximately 20 calls per minute (subject to change)".
//! Source: <https://developer.apple.com/library/archive/documentation/AudioVideo/Conceptual/iTuneSearchAPI/Searching.html>
//!
//! # Attribution
//!
//! Apple requires a "Download on iTunes" badge proximate to artwork display.
//! Mariner stores poster URLs only; client applications are responsible for
//! attribution.

use async_trait::async_trait;
use serde::Deserialize;
use std::time::Duration;

use crate::error::ProviderError;
use crate::http_client::{build_http_client, HttpClient};
use crate::traits::{MatchProvider, RateLimit};
use crate::types::{ProviderMediaType, ProviderMetadata, ProviderSearchResult};
use mariner_types::LibraryType;

const ITUNES_API_BASE: &str = "https://itunes.apple.com";

// ── Response types ──────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct ItunesSearchResponse {
    results: Vec<ItunesResult>,
}

#[derive(Debug, Deserialize)]
struct ItunesResult {
    #[serde(rename = "collectionId")]
    collection_id: Option<i64>,
    #[serde(rename = "collectionName")]
    collection_name: Option<String>,
    #[serde(rename = "artistName")]
    artist_name: Option<String>,
    #[serde(rename = "releaseDate")]
    release_date: Option<String>,
    #[serde(rename = "artworkUrl100")]
    artwork_url: Option<String>,
    #[serde(rename = "primaryGenreName")]
    genre_name: Option<String>,
}

// ── Provider ────────────────────────────────────────────────────────────────

pub struct ItunesProvider {
    client: HttpClient,
    base_url: String,
}

impl ItunesProvider {
    pub fn new() -> Result<Self, ProviderError> {
        let client = build_http_client()
            .map_err(|e| ProviderError::ProviderFailure(format!("http client: {e}")))?;
        Ok(Self {
            client,
            base_url: ITUNES_API_BASE.to_string(),
        })
    }

    #[cfg(test)]
    pub fn with_mock_base(client: HttpClient, base_url: String) -> Self {
        Self { client, base_url }
    }

    fn poster_url(artwork_url: &str) -> String {
        // Replace 100x100 with 600x600 for higher resolution.
        artwork_url.replace("100x100", "600x600")
    }
}

#[async_trait]
impl MatchProvider for ItunesProvider {
    fn name(&self) -> &'static str {
        "itunes"
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        Some(RateLimit {
            requests: 20,
            window: Duration::from_secs(60),
            source: "Apple iTunes Search API docs — ~20 calls/min",
        })
    }

    async fn search(
        &self,
        query: &str,
        library_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        if *library_type != LibraryType::Music {
            return Ok(vec![]);
        }

        let url = format!(
            "{}/search?term={}&media=music&entity=album&limit=10&country=US",
            self.base_url,
            urlencoding(query)
        );

        let resp =
            self.client.get(&url).send().await.map_err(|e| {
                ProviderError::ProviderFailure(format!("iTunes search request: {e}"))
            })?;

        match resp.status().as_u16() {
            200 => {}
            429 => {
                return Err(ProviderError::RateLimited(
                    "iTunes rate limit reached".into(),
                ));
            }
            s if s >= 500 => {
                return Err(ProviderError::ProviderFailure(format!(
                    "iTunes server error: {s}"
                )));
            }
            _ => return Ok(vec![]),
        }

        let body: ItunesSearchResponse = resp
            .json()
            .await
            .map_err(|e| ProviderError::ProviderFailure(format!("iTunes response parse: {e}")))?;

        let results: Vec<ProviderSearchResult> = body
            .results
            .into_iter()
            .filter_map(|r| {
                let id = r.collection_id?;
                let title = r.collection_name?;
                Some(ProviderSearchResult {
                    provider_id: format!("itunes-music-{id}"),
                    title,
                    year: r
                        .release_date
                        .as_ref()
                        .and_then(|d| d.split('-').next().and_then(|y| y.parse().ok())),
                    media_type: ProviderMediaType::Music,
                })
            })
            .collect();

        if results.is_empty() {
            return Err(ProviderError::NotFound(query.to_string()));
        }

        Ok(results)
    }

    async fn fetch_summary(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        // Music is not requestable; the lookup is already the full record.
        self.fetch_details(provider_id).await
    }

    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        let id = provider_id.strip_prefix("itunes-music-").ok_or_else(|| {
            ProviderError::NotFound(format!("invalid provider id: {provider_id}"))
        })?;

        let url = format!("{}/lookup?id={id}&entity=album&country=US", self.base_url);

        let resp =
            self.client.get(&url).send().await.map_err(|e| {
                ProviderError::ProviderFailure(format!("iTunes lookup request: {e}"))
            })?;

        match resp.status().as_u16() {
            200 => {}
            404 => {
                return Err(ProviderError::NotFound(format!(
                    "iTunes album not found: {id}"
                )));
            }
            429 => {
                return Err(ProviderError::RateLimited(
                    "iTunes rate limit reached".into(),
                ));
            }
            s => {
                return Err(ProviderError::ProviderFailure(format!(
                    "iTunes lookup HTTP {s}"
                )));
            }
        }

        let body: ItunesSearchResponse = resp
            .json()
            .await
            .map_err(|e| ProviderError::ProviderFailure(format!("iTunes response parse: {e}")))?;

        let result = body
            .results
            .into_iter()
            .next()
            .ok_or_else(|| ProviderError::NotFound(format!("iTunes album not found: {id}")))?;

        let title = result
            .collection_name
            .unwrap_or_else(|| "Unknown Album".into());

        let poster_url = result.artwork_url.as_deref().map(Self::poster_url);

        // Square cover art only — no landscape variant exists.
        let images = poster_url
            .as_deref()
            .map(|p| vec![crate::ProviderImage::new(p, "poster")])
            .unwrap_or_default();

        let genres: Vec<crate::types::ProviderGenre> = result
            .genre_name
            .map(|name| crate::types::ProviderGenre {
                provider_id: None,
                name,
                remote_ids: vec![],
            })
            .into_iter()
            .collect();

        let artist_credits: Vec<crate::types::ProviderArtistCredit> = result
            .artist_name
            .map(|name| crate::types::ProviderArtistCredit {
                provider_id: None,
                name,
                sort_name: None,
            })
            .into_iter()
            .collect();

        let year = result
            .release_date
            .as_ref()
            .and_then(|d| d.split('-').next().and_then(|y| y.parse().ok()));

        Ok(ProviderMetadata {
            provider_id: provider_id.to_string(),
            title,
            year,
            media_type: ProviderMediaType::Music,
            runtime: None,
            overview: None,
            poster_url,
            provider: "itunes".into(),
            release_date: result.release_date,
            vote_average: None,
            vote_count: None,
            content_rating: None,
            genres,
            cast: vec![],
            crew: vec![],
            seasons: vec![],
            artist_credits,
            images,
            ..Default::default()
        })
    }

    fn canonical_provider_id(&self, id: &str, _library_type: &LibraryType) -> String {
        if id.starts_with("itunes-music-") {
            return id.to_owned();
        }
        format!("itunes-music-{id}")
    }
}

use super::urlencoding;

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn itunes_search_music_returns_empty_for_non_music_library() {
        let p = ItunesProvider::new().unwrap();
        let results = p.search("test", &LibraryType::Movie).await.unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn itunes_poster_url_replaces_resolution() {
        let url = ItunesProvider::poster_url(
            "https://is1-ssl.mzstatic.com/image/thumb/Music/100x100.jpg",
        );
        assert!(url.contains("600x600"));
    }

    #[test]
    fn urlencoding_handles_spaces_and_special_chars() {
        let encoded = urlencoding("hello world & more");
        assert_eq!(encoded, "hello+world+%26+more");
    }

    // -- wiremock integration tests ---------------------------------------

    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn search_body() -> serde_json::Value {
        serde_json::json!({
            "results": [
                {
                    "collectionId": 12345,
                    "collectionName": "Test Album",
                    "artistName": "Test Artist",
                    "releaseDate": "2020-06-15T07:00:00Z",
                    "artworkUrl100": "https://example.com/100x100bb.jpg",
                    "primaryGenreName": "Rock"
                }
            ]
        })
    }

    fn empty_body() -> serde_json::Value {
        serde_json::json!({ "results": [] })
    }

    async fn mock_setup() -> (MockServer, ItunesProvider) {
        let server = MockServer::start().await;
        let client = crate::http_client::build_test_http_client();
        let provider = ItunesProvider::with_mock_base(client, server.uri());
        (server, provider)
    }

    #[tokio::test]
    async fn itunes_canonical_provider_id_scopes_bare_ids_and_passes_through_scoped() {
        let (server, provider) = mock_setup().await;
        println!("{server:?}"); // keep the server bound for the provider's lifetime
        assert_eq!(
            provider.canonical_provider_id("987", &LibraryType::Music),
            "itunes-music-987"
        );
        assert_eq!(
            provider.canonical_provider_id("itunes-music-987", &LibraryType::Music),
            "itunes-music-987"
        );
    }

    #[tokio::test]
    async fn itunes_search_returns_results() {
        let (server, provider) = mock_setup().await;
        Mock::given(method("GET"))
            .and(path("/search"))
            .respond_with(ResponseTemplate::new(200).set_body_json(search_body()))
            .mount(&server)
            .await;
        let results = provider
            .search("Test Album", &mariner_types::LibraryType::Music)
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_id, "itunes-music-12345");
        assert_eq!(results[0].title, "Test Album");
    }

    #[tokio::test]
    async fn itunes_search_empty_returns_not_found() {
        let (server, provider) = mock_setup().await;
        Mock::given(method("GET"))
            .and(path("/search"))
            .respond_with(ResponseTemplate::new(200).set_body_json(empty_body()))
            .mount(&server)
            .await;
        let err = provider
            .search("NoSuchAlbum", &mariner_types::LibraryType::Music)
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::NotFound(_)));
    }

    #[tokio::test]
    async fn itunes_search_429_returns_rate_limited() {
        let (server, provider) = mock_setup().await;
        Mock::given(method("GET"))
            .and(path("/search"))
            .respond_with(ResponseTemplate::new(429))
            .mount(&server)
            .await;
        let err = provider
            .search("Test Album", &mariner_types::LibraryType::Music)
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::RateLimited(_)));
    }

    #[tokio::test]
    async fn itunes_fetch_details_returns_metadata() {
        let (server, provider) = mock_setup().await;
        Mock::given(method("GET"))
            .and(path("/lookup"))
            .and(query_param("id", "12345"))
            .respond_with(ResponseTemplate::new(200).set_body_json(search_body()))
            .mount(&server)
            .await;
        let meta = provider.fetch_details("itunes-music-12345").await.unwrap();
        assert_eq!(meta.title, "Test Album");
        assert_eq!(meta.provider, "itunes");
        assert!(meta.poster_url.is_some());
    }

    #[tokio::test]
    async fn malformed_release_date_never_panics_and_yields_no_year() {
        // Regression: `d[..4]` panicked on short strings (byte-index out of
        // bounds) and on multibyte chars at the boundary. The year must be
        // extracted prefix-wise (`split('-')`) and degrade to None.
        for (id, release_date) in [
            ("11111", "\u{1f984}"),      // single multibyte char — old `d[..4]` panicked
            ("22222", "20\u{1f984}-01"), // multibyte before the separator
            ("33333", "not-a-date"),     // unparseable
        ] {
            let (server, provider) = mock_setup().await;
            let body = search_body();
            let results = body["results"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    let mut r = r.clone();
                    r["collectionId"] = serde_json::json!(id.parse::<i64>().unwrap());
                    r["releaseDate"] = serde_json::json!(release_date);
                    r
                })
                .collect::<Vec<_>>();
            Mock::given(method("GET"))
                .and(path("/lookup"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(serde_json::json!({"results": results})),
                )
                .mount(&server)
                .await;
            let meta = provider
                .fetch_details(&format!("itunes-music-{id}"))
                .await
                .unwrap();
            assert_eq!(
                meta.year, None,
                "release_date {release_date:?} must degrade to no year"
            );
        }
    }
}
