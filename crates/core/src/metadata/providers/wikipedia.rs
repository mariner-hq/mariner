//! Wikipedia/Wikidata field enricher.
//!
//! Implements [`FieldEnricher`] — fills `overview` and `genres` for items
//! that were matched by another provider. Never overwrites existing fields.
//!
//! # Strategy
//!
//! - **Movies/TV:** Use the MediaWiki Action API to search for the title +
//!   year and fetch the first paragraph of the matching article as overview.
//!   The Wikipedia language subdomain is derived from the configured
//!   `metadata_language` (e.g. "fr-FR" → "fr.wikipedia.org").
//! - **Music:** Use Wikidata SPARQL to query genre tags for the matched
//!   artist (requires a Wikidata Q-ID; MusicBrainz provides this via
//!   cross-references in a future enhancement). If no Q-ID is available,
//!   the enricher skips music items.
//!
//! # Rate limiting
//!
//! MediaWiki: 1 req/s (etiquette, not a hard limit).
//! WDQS SPARQL: serial only (max 5 parallel per IP, but we use 1 to be safe).
//! Source: <https://www.mediawiki.org/wiki/API:Etiquette>
//!
//! # User-Agent
//!
//! Wikimedia requires a descriptive User-Agent with contact info:
//! `Mariner/0.1.0 (https://github.com/mariner-hq/mariner)`
//!
//! # Merge contract
//!
//! This enricher MUST NOT overwrite fields already set by the match provider.
//! It checks `is_none()` / `is_empty()` before setting any field.

use async_trait::async_trait;
use serde::Deserialize;
use std::time::Duration;

use crate::metadata::error::ProviderError;
use crate::metadata::http_client::{build_http_client, HttpClient};
use crate::metadata::traits::{FieldEnricher, RateLimit};
use crate::metadata::types::ProviderMetadata;
use crate::models::LibraryType;

// ── Response types ──────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct SearchResponse {
    query: Option<SearchQuery>,
}

#[derive(Debug, Deserialize)]
struct SearchQuery {
    search: Vec<SearchResult>,
}

#[derive(Debug, Deserialize)]
struct SearchResult {
    pageid: i64,
}

#[derive(Debug, Deserialize)]
struct ExtractResponse {
    query: Option<ExtractQuery>,
}

#[derive(Debug, Deserialize)]
struct ExtractQuery {
    pages: std::collections::HashMap<String, ExtractPage>,
}

#[derive(Debug, Deserialize, Clone)]
struct ExtractPage {
    extract: Option<String>,
}

// ── Provider ────────────────────────────────────────────────────────────────

pub struct WikipediaEnricher {
    client: HttpClient,
    base_url: String,
    user_agent: String,
}

impl WikipediaEnricher {
    /// `public_url` is the server's externally-visible URL (from config).
    /// Pass `None` to use a global default contact URL.
    ///
    /// `language` is a BCP 47 language tag (e.g. "en-US", "fr-FR").
    /// The Wikipedia language subdomain is derived from the primary language
    /// component ("en-US" → "en", "fr-FR" → "fr"). Pass `None` for "en".
    pub fn new(public_url: Option<&str>, language: Option<&str>) -> Result<Self, ProviderError> {
        let client = build_http_client()
            .map_err(|e| ProviderError::ProviderFailure(format!("http client: {e}")))?;
        let contact = public_url.unwrap_or("https://github.com/mariner-hq/mariner");
        let lang = language.and_then(|l| l.split('-').next()).unwrap_or("en");
        let base_url = format!("https://{lang}.wikipedia.org/w/api.php");
        Ok(Self {
            client,
            base_url,
            user_agent: format!("Mariner/0.1.0 ({contact})"),
        })
    }

    #[cfg(test)]
    pub fn with_mock_base(client: HttpClient, base_url: String) -> Self {
        Self {
            client,
            base_url,
            user_agent: "Mariner/0.1.0 (https://github.com/mariner-hq/mariner)".to_string(),
        }
    }
}

#[async_trait]
impl FieldEnricher for WikipediaEnricher {
    fn name(&self) -> &'static str {
        "wikipedia"
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        Some(RateLimit {
            requests: 1,
            window: Duration::from_secs(1),
            source: "MediaWiki API Etiquette — no hard limit, be considerate",
        })
    }

    /// Only movies/TV with a missing overview actually hit the network —
    /// the merge contract never overwrites a match-provider overview, and the
    /// music branch is a no-op (no Wikidata Q-ID source yet). The gateway
    /// uses this to skip the 1 req/s pace for items this enricher would
    /// skip anyway (without it, every matched item pays a 1s Wikipedia wait
    /// and the whole pipeline serializes at ~1 item/s).
    fn needs_enrichment(&self, metadata: &ProviderMetadata, library_type: &LibraryType) -> bool {
        match library_type {
            LibraryType::Movie | LibraryType::Tv => metadata.overview.is_none(),
            _ => false,
        }
    }

    async fn enrich(
        &self,
        metadata: &mut ProviderMetadata,
        library_type: &LibraryType,
    ) -> Result<(), ProviderError> {
        match library_type {
            LibraryType::Movie | LibraryType::Tv => {
                self.enrich_overview(metadata, library_type).await
            }
            LibraryType::Music => {
                // Music genre enrichment via Wikidata SPARQL requires a
                // Wikidata Q-ID from the match provider. Not yet implemented —
                // MusicBrainz cross-references will provide this in a future
                // enhancement.
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

impl WikipediaEnricher {
    /// Fill `metadata.overview` from a Wikipedia article if currently empty.
    async fn enrich_overview(
        &self,
        metadata: &mut ProviderMetadata,
        library_type: &LibraryType,
    ) -> Result<(), ProviderError> {
        // Merge contract: never overwrite existing overview
        if metadata.overview.is_some() {
            return Ok(());
        }

        // Build search query
        let media_kind = match library_type {
            LibraryType::Movie => "film",
            LibraryType::Tv => "tv series",
            _ => return Ok(()),
        };

        let search_term = if let Some(year) = metadata.year {
            format!("{} {} {}", metadata.title, year, media_kind)
        } else {
            format!("{} {}", metadata.title, media_kind)
        };

        // Phase 1: Search for the article
        let pageid = match self.search_wikipedia(&search_term).await {
            Ok(Some(id)) => id,
            Ok(None) => return Ok(()), // no match — not an error
            Err(_) => return Ok(()),   // API error — best-effort
        };

        // Phase 2: Fetch the extract
        let extract = match self.fetch_extract(pageid).await {
            Ok(Some(text)) => text,
            Ok(None) => return Ok(()),
            Err(_) => return Ok(()),
        };

        metadata.overview = Some(extract);
        Ok(())
    }

    /// Search Wikipedia for a term, return the first page ID.
    async fn search_wikipedia(&self, term: &str) -> Result<Option<i64>, ProviderError> {
        let url = format!(
            "{}?action=query&list=search&srsearch={}&format=json&srlimit=3",
            self.base_url,
            urlencoding(term)
        );

        let resp = self
            .client
            .get(&url)
            .header("User-Agent", &self.user_agent)
            .send()
            .await
            .map_err(|e| ProviderError::ProviderFailure(format!("Wikipedia search: {e}")))?;

        if !resp.status().is_success() {
            return Ok(None);
        }

        let body: SearchResponse = resp
            .json()
            .await
            .map_err(|_| ProviderError::ProviderFailure("Wikipedia search parse error".into()))?;

        Ok(body
            .query
            .and_then(|q| q.search.into_iter().next())
            .map(|r| r.pageid))
    }

    /// Fetch the lead extract for a Wikipedia page.
    async fn fetch_extract(&self, pageid: i64) -> Result<Option<String>, ProviderError> {
        let url = format!(
            "{}?action=query&prop=extracts&exintro=1\
             &explaintext=1&pageids={pageid}&format=json",
            self.base_url
        );

        let resp = self
            .client
            .get(&url)
            .header("User-Agent", &self.user_agent)
            .send()
            .await
            .map_err(|e| ProviderError::ProviderFailure(format!("Wikipedia extract: {e}")))?;

        if !resp.status().is_success() {
            return Ok(None);
        }

        let body: ExtractResponse = resp
            .json()
            .await
            .map_err(|_| ProviderError::ProviderFailure("Wikipedia extract parse error".into()))?;

        Ok(body
            .query
            .and_then(|q| q.pages.values().next().cloned())
            .and_then(|p| p.extract))
    }
}

use super::urlencoding;

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wikipedia_enricher_has_correct_name() {
        let e = WikipediaEnricher::new(None, None).unwrap();
        assert_eq!(e.name(), "wikipedia");
    }

    #[tokio::test]
    async fn wikipedia_enricher_skips_when_overview_already_present() {
        let e = WikipediaEnricher::new(None, None).unwrap();
        let mut meta = ProviderMetadata {
            provider_id: "test".into(),
            title: "Test Movie".into(),
            year: Some(2020),
            media_type: crate::metadata::types::ProviderMediaType::Movie,
            runtime: None,
            overview: Some("Already has overview".into()),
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
        // Should return Ok without modifying the overview
        let result = e.enrich(&mut meta, &LibraryType::Movie).await;
        assert!(result.is_ok());
        assert_eq!(meta.overview, Some("Already has overview".into()));
    }

    #[test]
    fn urlencoding_handles_spaces_and_special_chars() {
        let encoded = urlencoding("hello world & film");
        assert_eq!(encoded, "hello+world+%26+film");
    }

    // ── Wiremock tests ───────────────────────────────────────────────────

    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn search_response(pageid: i64, title: &str) -> serde_json::Value {
        serde_json::json!({
            "query": {
                "search": [
                    { "pageid": pageid, "title": title }
                ]
            }
        })
    }

    fn extract_response(pageid: i64, extract: &str) -> serde_json::Value {
        serde_json::json!({
            "query": {
                "pages": {
                    pageid.to_string(): {
                        "pageid": pageid,
                        "extract": extract
                    }
                }
            }
        })
    }

    async fn mock_setup() -> (MockServer, WikipediaEnricher) {
        let server = MockServer::start().await;
        let client = crate::metadata::http_client::build_test_http_client();
        let enricher = WikipediaEnricher::with_mock_base(client, server.uri());
        (server, enricher)
    }

    #[tokio::test]
    async fn wikipedia_fills_empty_overview() {
        let (server, enricher) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/"))
            .and(query_param("action", "query"))
            .and(query_param("list", "search"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(search_response(42, "Test Movie")),
            )
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/"))
            .and(query_param("action", "query"))
            .and(query_param("prop", "extracts"))
            .and(query_param("pageids", "42"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(extract_response(42, "A test overview.")),
            )
            .mount(&server)
            .await;

        let mut meta = ProviderMetadata {
            provider_id: "test".into(),
            title: "Test Movie".into(),
            year: Some(2020),
            media_type: crate::metadata::types::ProviderMediaType::Movie,
            runtime: None,
            overview: None,
            poster_url: None,
            provider: "stub".into(),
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

        enricher
            .enrich(&mut meta, &LibraryType::Movie)
            .await
            .unwrap();
        assert_eq!(meta.overview, Some("A test overview.".into()));
    }

    #[tokio::test]
    async fn wikipedia_does_not_overwrite_existing_overview() {
        let (_server, enricher) = mock_setup().await;

        // Don't mount any mocks — if the enricher calls the API, the test will fail
        // because no mock matches. The enricher should return early.

        let mut meta = ProviderMetadata {
            provider_id: "test".into(),
            title: "Test Movie".into(),
            year: Some(2020),
            media_type: crate::metadata::types::ProviderMediaType::Movie,
            runtime: None,
            overview: Some("Already present".into()),
            poster_url: None,
            provider: "stub".into(),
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

        enricher
            .enrich(&mut meta, &LibraryType::Movie)
            .await
            .unwrap();
        assert_eq!(meta.overview, Some("Already present".into()));
    }

    #[tokio::test]
    async fn wikipedia_handles_api_error_gracefully() {
        let (server, enricher) = mock_setup().await;

        Mock::given(method("GET"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;

        let mut meta = ProviderMetadata {
            provider_id: "test".into(),
            title: "Test Movie".into(),
            year: Some(2020),
            media_type: crate::metadata::types::ProviderMediaType::Movie,
            runtime: None,
            overview: None,
            poster_url: None,
            provider: "stub".into(),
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

        // Should NOT panic or error — enrichers are best-effort.
        let result = enricher.enrich(&mut meta, &LibraryType::Movie).await;
        assert!(result.is_ok());
        assert!(meta.overview.is_none());
    }
}
