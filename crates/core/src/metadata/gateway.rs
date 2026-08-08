//! Provider gateway — resolves metadata by walking the configured pipeline.
//!
//! The [`Gateway`] replaces the hardcoded provider precedence in
//! `EnrichmentService::search_and_fetch` with a configurable, per-library-type
//! ordered pipeline of match providers and field enrichers.
//!
//! # Pipeline
//!
//! 1. Walk match providers in order. Fall through on `NotFound`/empty results
//!    only. Abort on `ProviderFailure`, `RateLimited`, `InvalidCredentials`.
//! 2. If a match is found, run all field enrichers on the result.
//! 3. Field enrichers are best-effort — a failure logs and continues.

use std::collections::HashMap;
use std::sync::Arc;

use crate::filename_parser::ParsedFilename;
use crate::metadata::error::{GatewayError, ProviderError};
use crate::metadata::pacing::RateLimiter;
use crate::metadata::traits::{FieldEnricher, MatchProvider, RateLimit};
use crate::metadata::types::{ProviderMetadata, ProviderSearchResult};
use crate::models::LibraryType;

// ── Gateway ─────────────────────────────────────────────────────────────────

/// The provider gateway: resolves metadata by walking the configured pipeline
/// per library type.
#[derive(Clone)]
pub struct Gateway {
    /// Ordered match providers per library type.
    match_providers: HashMap<LibraryType, Vec<Arc<dyn MatchProvider>>>,

    /// Field enrichers per library type.
    field_enrichers: HashMap<LibraryType, Vec<Arc<dyn FieldEnricher>>>,

    /// Per-provider rate limiter, keyed by provider name.
    pacers: HashMap<&'static str, Arc<RateLimiter>>,
}

impl Gateway {
    /// Create an empty gateway. Use [`Gateway::with_match_providers`] and
    /// [`Gateway::with_field_enrichers`] to populate it.
    pub fn new() -> Self {
        Self {
            match_providers: HashMap::new(),
            field_enrichers: HashMap::new(),
            pacers: HashMap::new(),
        }
    }

    /// Register match providers for a library type. Order matters — first
    /// successful match wins.
    pub fn with_match_providers(
        mut self,
        library_type: LibraryType,
        providers: Vec<Arc<dyn MatchProvider>>,
    ) -> Self {
        for p in &providers {
            self.register_pacer(p.name(), p.rate_limit());
        }
        self.match_providers.insert(library_type, providers);
        self
    }

    /// Register field enrichers for a library type. All enrichers run after a
    /// successful match.
    pub fn with_field_enrichers(
        mut self,
        library_type: LibraryType,
        enrichers: Vec<Arc<dyn FieldEnricher>>,
    ) -> Self {
        for e in &enrichers {
            self.register_pacer(e.name(), e.rate_limit());
        }
        self.field_enrichers.insert(library_type, enrichers);
        self
    }

    /// Resolve metadata for a parsed filename.
    ///
    /// Returns `(metadata, needs_review)` where `needs_review` is `true` if
    /// the match was ambiguous (multiple results, couldn't disambiguate by
    /// year).
    pub async fn resolve(
        &self,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
    ) -> Result<(ProviderMetadata, bool), GatewayError> {
        // Step 1: Walk match providers
        let match_providers = self
            .match_providers
            .get(library_type)
            .ok_or(GatewayError::NoMatchProvider(*library_type))?;

        let mut selected: Option<(ProviderMetadata, bool)> = None;

        for mp in match_providers {
            self.pace(mp.name()).await;

            // Include the year in the search query when available — this
            // dramatically improves disambiguation for common titles and
            // helps providers like TMDb rank the right result first.
            let query = if let Some(year) = parsed.year {
                format!("{} {}", parsed.title, year)
            } else {
                parsed.title.clone()
            };

            let results = mp.search(&query, library_type).await;

            match results {
                Ok(results) if !results.is_empty() => {
                    let selection = select_best(results, parsed)?;

                    self.pace(mp.name()).await;
                    let meta = mp.fetch_details(&selection.provider_id).await?;

                    selected = Some((meta, selection.needs_review));
                    break;
                }
                Ok(_) | Err(ProviderError::NotFound(_)) => {
                    continue;
                }
                Err(e) => {
                    return Err(GatewayError::from(e));
                }
            }
        }

        let (mut metadata, needs_review) = selected.ok_or(GatewayError::Exhausted)?;

        // Step 2: Run field enrichers (best-effort)
        if let Some(enrichers) = self.field_enrichers.get(library_type) {
            for enricher in enrichers {
                self.pace(enricher.name()).await;
                if let Err(e) = enricher.enrich(&mut metadata, library_type).await {
                    tracing::warn!(
                        enricher = enricher.name(),
                        error = %e,
                        "field enricher failed — continuing"
                    );
                }
            }
        }

        Ok((metadata, needs_review))
    }

    // ── private helpers ─────────────────────────────────────────────────

    fn register_pacer(&mut self, name: &'static str, limit: Option<RateLimit>) {
        if let Some(limit) = limit {
            self.pacers
                .entry(name)
                .or_insert_with(|| Arc::new(RateLimiter::new(&limit)));
        }
    }

    async fn pace(&self, name: &str) {
        if let Some(pacer) = self.pacers.get(name) {
            pacer.acquire().await;
        }
    }
}

impl Default for Gateway {
    fn default() -> Self {
        Self::new()
    }
}

// ── Result selection ────────────────────────────────────────────────────────

struct SearchSelection {
    provider_id: String,
    needs_review: bool,
}

/// Select the best result from a search, tracking ambiguity.
fn select_best(
    mut results: Vec<ProviderSearchResult>,
    parsed: &ParsedFilename,
) -> Result<SearchSelection, ProviderError> {
    if results.is_empty() {
        return Err(ProviderError::NotFound(
            "search returned empty results (provider contract violation)".into(),
        ));
    }

    if results.len() == 1 {
        return Ok(SearchSelection {
            provider_id: results.remove(0).provider_id,
            needs_review: false,
        });
    }

    // Try to disambiguate by year.
    if let Some(parsed_year) = parsed.year {
        let year_matches: Vec<_> = results
            .iter()
            .filter(|r| r.year == Some(parsed_year))
            .collect();
        if year_matches.len() == 1 {
            return Ok(SearchSelection {
                provider_id: year_matches[0].provider_id.clone(),
                needs_review: false,
            });
        }
    }

    // Multiple results, couldn't disambiguate — auto-select first, flag.
    Ok(SearchSelection {
        provider_id: results.remove(0).provider_id,
        needs_review: true,
    })
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::providers::{NotFoundProvider, StubProvider};
    use crate::metadata::types::ProviderMediaType;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn stub_match() -> Arc<dyn MatchProvider> {
        Arc::new(StubProvider::new())
    }

    fn stub_not_found() -> Arc<dyn MatchProvider> {
        Arc::new(NotFoundProvider)
    }

    fn parsed(title: &str, year: Option<i64>) -> ParsedFilename {
        ParsedFilename {
            title: title.into(),
            year,
            season: None,
            episodes: vec![],
            album_hint: None,
            artist_hint: None,
            track_number: None,
        }
    }

    // ── Basic ────────────────────────────────────────────────────────────

    #[tokio::test]
    async fn gateway_falls_through_on_not_found() {
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_not_found(), stub_match()]);
        let (meta, needs_review) = gateway
            .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
            .await
            .unwrap();
        assert_eq!(meta.title, "Example Title");
        assert!(!needs_review);
    }

    #[tokio::test]
    async fn gateway_respects_provider_order() {
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_not_found(), stub_match()]);
        let result = gateway
            .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
            .await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn gateway_returns_no_match_provider_for_unconfigured_type() {
        let gateway = Gateway::new();
        let result = gateway
            .resolve(&parsed("test", None), &LibraryType::Movie)
            .await;
        assert!(matches!(result, Err(GatewayError::NoMatchProvider(_))));
    }

    #[tokio::test]
    async fn gateway_returns_exhausted_when_no_provider_matches() {
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![stub_not_found()]);
        let result = gateway
            .resolve(&parsed("test", None), &LibraryType::Movie)
            .await;
        assert!(matches!(result, Err(GatewayError::Exhausted)));
    }

    // ── Abort-on-non-NotFound errors ─────────────────────────────────────

    #[tokio::test]
    async fn gateway_aborts_on_provider_failure_no_fallthrough() {
        struct FailingProvider;
        #[async_trait::async_trait]
        impl MatchProvider for FailingProvider {
            fn name(&self) -> &'static str {
                "failing"
            }
            async fn search(
                &self,
                _q: &str,
                _lt: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Err(ProviderError::ProviderFailure("boom".into()))
            }
            async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(FailingProvider), stub_match()],
        );
        let result = gateway
            .resolve(&parsed("test", None), &LibraryType::Movie)
            .await;
        assert!(matches!(result, Err(GatewayError::Aborted(_))));
    }

    #[tokio::test]
    async fn gateway_aborts_on_rate_limited_no_fallthrough() {
        struct RateLimitedProvider;
        #[async_trait::async_trait]
        impl MatchProvider for RateLimitedProvider {
            fn name(&self) -> &'static str {
                "ratelimited"
            }
            async fn search(
                &self,
                _q: &str,
                _lt: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Err(ProviderError::RateLimited("slow down".into()))
            }
            async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(RateLimitedProvider), stub_match()],
        );
        let result = gateway
            .resolve(&parsed("test", None), &LibraryType::Movie)
            .await;
        assert!(matches!(result, Err(GatewayError::Aborted(_))));
    }

    #[tokio::test]
    async fn gateway_aborts_on_invalid_credentials_no_fallthrough() {
        struct BadCredsProvider;
        #[async_trait::async_trait]
        impl MatchProvider for BadCredsProvider {
            fn name(&self) -> &'static str {
                "badcreds"
            }
            async fn search(
                &self,
                _q: &str,
                _lt: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Err(ProviderError::InvalidCredentials("expired".into()))
            }
            async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
                unreachable!()
            }
        }

        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(BadCredsProvider), stub_match()],
        );
        let result = gateway
            .resolve(&parsed("test", None), &LibraryType::Movie)
            .await;
        assert!(matches!(result, Err(GatewayError::Aborted(_))));
    }

    // ── Enricher behavior ────────────────────────────────────────────────

    #[tokio::test]
    async fn gateway_runs_field_enricher_after_match() {
        struct TrackingEnricher {
            called: AtomicBool,
        }
        #[async_trait::async_trait]
        impl FieldEnricher for TrackingEnricher {
            fn name(&self) -> &'static str {
                "tracking"
            }
            async fn enrich(
                &self,
                _m: &mut ProviderMetadata,
                _lt: &LibraryType,
            ) -> Result<(), ProviderError> {
                self.called.store(true, Ordering::SeqCst);
                Ok(())
            }
        }

        let enricher = Arc::new(TrackingEnricher {
            called: AtomicBool::new(false),
        });
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_match()])
            .with_field_enrichers(LibraryType::Movie, vec![enricher.clone()]);

        let result = gateway
            .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
            .await;
        assert!(result.is_ok());
        assert!(enricher.called.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn gateway_enricher_failure_does_not_fail_item() {
        struct FailingEnricher;
        #[async_trait::async_trait]
        impl FieldEnricher for FailingEnricher {
            fn name(&self) -> &'static str {
                "failing"
            }
            async fn enrich(
                &self,
                _m: &mut ProviderMetadata,
                _lt: &LibraryType,
            ) -> Result<(), ProviderError> {
                Err(ProviderError::ProviderFailure("enricher down".into()))
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_match()])
            .with_field_enrichers(LibraryType::Movie, vec![Arc::new(FailingEnricher)]);

        let result = gateway
            .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
            .await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn gateway_does_not_run_enricher_when_no_match() {
        struct TrackingEnricher {
            called: AtomicBool,
        }
        #[async_trait::async_trait]
        impl FieldEnricher for TrackingEnricher {
            fn name(&self) -> &'static str {
                "tracking"
            }
            async fn enrich(
                &self,
                _m: &mut ProviderMetadata,
                _lt: &LibraryType,
            ) -> Result<(), ProviderError> {
                self.called.store(true, Ordering::SeqCst);
                Ok(())
            }
        }

        let enricher = Arc::new(TrackingEnricher {
            called: AtomicBool::new(false),
        });
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_not_found()])
            .with_field_enrichers(LibraryType::Movie, vec![enricher.clone()]);

        let result = gateway
            .resolve(&parsed("test", None), &LibraryType::Movie)
            .await;
        assert!(result.is_err());
        assert!(!enricher.called.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn gateway_enricher_preserves_match_provider_fields() {
        // Use a custom match provider that returns metadata with NO overview,
        // so the enricher's fill path is exercised. At the same time, verify
        // that fields the match provider DID set (title, year) are untouched.
        struct NoOverviewProvider;
        #[async_trait::async_trait]
        impl MatchProvider for NoOverviewProvider {
            fn name(&self) -> &'static str {
                "no_overview"
            }
            async fn search(
                &self,
                _q: &str,
                _lt: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                Ok(vec![ProviderSearchResult {
                    provider_id: "no_overview-1".into(),
                    title: "Test Movie".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                }])
            }
            async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "no_overview-1".into(),
                    title: "Test Movie".into(),
                    year: Some(2020),
                    media_type: ProviderMediaType::Movie,
                    runtime: None,
                    overview: None, // deliberately empty
                    poster_url: None,
                    provider: "no_overview".into(),
                    release_date: None,
                    vote_average: None,
                    vote_count: None,
                    content_rating: None,
                    genres: vec![],
                    cast: vec![],
                    crew: vec![],
                    seasons: vec![],
                    artist_credits: vec![],
                })
            }
        }

        struct FillingEnricher;
        #[async_trait::async_trait]
        impl FieldEnricher for FillingEnricher {
            fn name(&self) -> &'static str {
                "filler"
            }
            async fn enrich(
                &self,
                metadata: &mut ProviderMetadata,
                _lt: &LibraryType,
            ) -> Result<(), ProviderError> {
                if metadata.overview.is_none() {
                    metadata.overview = Some("enriched overview".into());
                }
                // Only touches overview — other fields left intact.
                Ok(())
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![Arc::new(NoOverviewProvider)])
            .with_field_enrichers(LibraryType::Movie, vec![Arc::new(FillingEnricher)]);

        let (meta, _) = gateway
            .resolve(&parsed("Test Movie", Some(2020)), &LibraryType::Movie)
            .await
            .unwrap();

        // Match provider set the title — enricher must not overwrite it.
        assert_eq!(meta.title, "Test Movie");
        // Enricher filled the empty overview.
        assert_eq!(meta.overview.as_deref(), Some("enriched overview"));
    }

    // ── select_best ──────────────────────────────────────────────────────

    #[tokio::test]
    async fn select_best_single_result_is_auto_selected() {
        let results = vec![ProviderSearchResult {
            provider_id: "stub-movie-example_title".into(),
            title: "Example Title".into(),
            year: Some(2010),
            media_type: ProviderMediaType::Movie,
        }];
        let parsed = parsed("Example Title", Some(2010));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "stub-movie-example_title");
        assert!(!sel.needs_review);
    }

    #[tokio::test]
    async fn select_best_year_disambiguation_picks_correct_year() {
        let results = vec![
            ProviderSearchResult {
                provider_id: "old".into(),
                title: "Movie".into(),
                year: Some(1999),
                media_type: ProviderMediaType::Movie,
            },
            ProviderSearchResult {
                provider_id: "new".into(),
                title: "Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
            },
        ];
        let parsed = parsed("Movie", Some(2020));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "new");
        assert!(!sel.needs_review);
    }

    #[tokio::test]
    async fn select_best_ambiguous_flags_needs_review() {
        let results = vec![
            ProviderSearchResult {
                provider_id: "a".into(),
                title: "Movie".into(),
                year: None,
                media_type: ProviderMediaType::Movie,
            },
            ProviderSearchResult {
                provider_id: "b".into(),
                title: "Movie".into(),
                year: None,
                media_type: ProviderMediaType::Movie,
            },
        ];
        let parsed = parsed("Movie", None);
        let sel = select_best(results, &parsed).unwrap();
        assert!(sel.needs_review);
    }
}
