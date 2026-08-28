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

        // Include the year in the search query when available — this
        // dramatically improves disambiguation for common titles and helps
        // providers like TMDb rank the right result first. If every provider
        // exhausts with the year appended, retry once without it: for
        // transliterated / non-English titles the year token can push the
        // query past TMDb's relevance cutoff ("Al Zeer Salem 2000" finds
        // nothing; "Al Zeer Salem" matches).
        let queries = match parsed.year {
            Some(year) => vec![format!("{} {}", parsed.title, year), parsed.title.clone()],
            None => vec![parsed.title.clone()],
        };

        let mut selected: Option<(ProviderMetadata, bool)> = None;
        for query in &queries {
            match self
                .walk_match_providers(match_providers, parsed, library_type, query)
                .await
            {
                Ok(Some(sel)) => {
                    selected = Some(sel);
                    break;
                }
                Ok(None) => continue,
                // Ambiguous: don't retry a less-specific query — it can only
                // be MORE ambiguous (A1: never auto-pick a maybe-wrong match).
                Err(GatewayError::Ambiguous) => return Err(GatewayError::Ambiguous),
                Err(e) => return Err(e),
            }
        }

        let (mut metadata, needs_review) = selected.ok_or_else(|| {
            let last_query = queries.last().map(String::as_str).unwrap_or_default();
            tracing::info!(
                query = last_query,
                "no match — all metadata providers exhausted"
            );
            GatewayError::Exhausted
        })?;

        // Step 2: Run field enrichers (best-effort)
        if let Some(enrichers) = self.field_enrichers.get(library_type) {
            for enricher in enrichers {
                // Skip pacing AND calling entirely when the enricher has
                // nothing to do for this item. A rate-limited enricher
                // (Wikipedia at 1 req/s) would otherwise tax every item with
                // a wait even when it skips — serializing the whole pipeline
                // at the enricher's rate regardless of worker concurrency.
                if !enricher.needs_enrichment(&metadata, library_type) {
                    continue;
                }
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

    /// The distinct match-provider display names configured for any library
    /// type — the health page's manual-resolve provider picker.
    pub fn match_provider_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .match_providers
            .values()
            .flatten()
            .map(|p| p.name().to_owned())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// The FIRST configured match provider for a library type (config order) —
    /// the default the manual-resolve modal should preselect for that media
    /// type. Returns `None` when the type has no match providers configured.
    pub fn default_provider_for(&self, library_type: &LibraryType) -> Option<String> {
        self.match_providers
            .get(library_type)
            .and_then(|providers| providers.first())
            .map(|p| p.name().to_owned())
    }

    /// Run a raw search against **one** named provider (case-insensitive),
    /// returning every candidate — the manual-resolve modal's search step.
    /// The gateway's auto-selection is bypassed: the human picks.
    pub async fn search_provider(
        &self,
        name: &str,
        query: &str,
        library_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, GatewayError> {
        let provider = self.find_match_provider(name, library_type)?;
        self.pace(provider.name()).await;
        Ok(provider.search(query, library_type).await?)
    }

    /// Fetch full details for a provider id through **one** named provider
    /// (case-insensitive) — the manual-resolve modal's confirm step. The
    /// caller persists the result.
    pub async fn fetch_provider_details(
        &self,
        name: &str,
        provider_id: &str,
        library_type: &LibraryType,
    ) -> Result<ProviderMetadata, GatewayError> {
        let provider = self.find_match_provider(name, library_type)?;
        self.pace(provider.name()).await;
        let canonical_id = provider.canonical_provider_id(provider_id, library_type);
        Ok(provider.fetch_details(&canonical_id).await?)
    }

    /// Locate a match provider by display name (case-insensitive) among the
    /// providers registered for this library type.
    fn find_match_provider(
        &self,
        name: &str,
        library_type: &LibraryType,
    ) -> Result<Arc<dyn MatchProvider>, GatewayError> {
        let providers = self
            .match_providers
            .get(library_type)
            .ok_or(GatewayError::NoMatchProvider(*library_type))?;
        providers
            .iter()
            .find(|p| p.name().eq_ignore_ascii_case(name))
            .cloned()
            .ok_or_else(|| GatewayError::ProviderNotConfigured(name.to_owned()))
    }

    /// Walk the match providers in order with a single query, returning the
    /// first successful match. Returns `None` when every provider falls
    /// through (NotFound/empty only) and aborts on `ProviderFailure`,
    /// `RateLimited`, or `InvalidCredentials` — same semantics as the outer
    /// fall-through.
    async fn walk_match_providers(
        &self,
        match_providers: &[Arc<dyn MatchProvider>],
        parsed: &ParsedFilename,
        library_type: &LibraryType,
        query: &str,
    ) -> Result<Option<(ProviderMetadata, bool)>, GatewayError> {
        let mut saw_ambiguous = false;
        for mp in match_providers {
            self.pace(mp.name()).await;

            // Pre-alpha: log the exact query at info so operator logs show
            // what was sent to each provider without running at debug level.
            // The field is truncated so a hostile/typo'd query can't balloon
            // the log line (M14).
            let log_query = crate::util::truncate_chars(query, 200);
            tracing::info!(
                query = %log_query,
                provider = mp.name(),
                media_type = ?library_type,
                "metadata provider search"
            );

            let results = mp.search(query, library_type).await;

            match results {
                Ok(results) if !results.is_empty() => match select_best(results, parsed) {
                    Ok(selection) => {
                        self.pace(mp.name()).await;
                        let meta = mp.fetch_details(&selection.provider_id).await?;
                        return Ok(Some((meta, selection.needs_review)));
                    }
                    // Ambiguous (multiple equally-plausible candidates) — do
                    // NOT auto-pick (A1). The next provider may have a cleaner
                    // catalog, so keep walking; if every provider is
                    // ambiguous we surface `GatewayError::Ambiguous` below.
                    Err(ProviderError::AmbiguousMatch(_)) => {
                        saw_ambiguous = true;
                        continue;
                    }
                    Err(e) => return Err(GatewayError::from(e)),
                },
                Ok(_) | Err(ProviderError::NotFound(_)) => continue,
                Err(e) => return Err(GatewayError::from(e)),
            }
        }
        if saw_ambiguous {
            return Err(GatewayError::Ambiguous);
        }
        Ok(None)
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

impl std::fmt::Debug for SearchSelection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchSelection")
            .field("provider_id", &self.provider_id)
            .field("needs_review", &self.needs_review)
            .finish()
    }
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

    // Multiple results, couldn't disambiguate — do NOT auto-pick (A1: never
    // present a maybe-wrong match as correct). The caller surfaces this as
    // `GatewayError::Ambiguous` and stores nothing; the admin resolves it.
    Err(ProviderError::AmbiguousMatch(format!(
        "{} candidates for '{}', none year-unique",
        results.len(),
        parsed.title
    )))
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::providers::{NotFoundProvider, StubProvider};
    use crate::metadata::types::ProviderMediaType;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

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

    // ── Year-less fallback ─────────────────────────────────────────────

    /// Always matches; counts search calls so tests can assert how many
    /// query passes ran.
    struct CountingProvider {
        calls: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl MatchProvider for CountingProvider {
        fn name(&self) -> &'static str {
            "counting"
        }
        async fn search(
            &self,
            _q: &str,
            _lt: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(vec![ProviderSearchResult {
                provider_id: "counting-1".into(),
                title: "Example Title".into(),
                year: Some(2010),
                media_type: ProviderMediaType::Movie,
            }])
        }
        async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
            Ok(ProviderMetadata {
                provider_id: "counting-1".into(),
                title: "Example Title".into(),
                year: Some(2010),
                media_type: ProviderMediaType::Movie,
                runtime: None,
                overview: None,
                poster_url: None,
                provider: "counting".into(),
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
            })
        }
    }

    #[tokio::test]
    async fn gateway_retries_without_year_when_year_query_exhausts() {
        struct YearSensitiveProvider {
            calls: AtomicUsize,
        }
        #[async_trait::async_trait]
        impl MatchProvider for YearSensitiveProvider {
            fn name(&self) -> &'static str {
                "year_sensitive"
            }
            async fn search(
                &self,
                query: &str,
                _lt: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if query == "Example Title 2007" {
                    // The year-bearing query finds nothing — the exact
                    // transliterated-title case from production logs.
                    return Err(ProviderError::NotFound(query.to_owned()));
                }
                Ok(vec![ProviderSearchResult {
                    provider_id: "year_sensitive-1".into(),
                    title: "Example Title".into(),
                    year: Some(2007),
                    media_type: ProviderMediaType::Movie,
                }])
            }
            async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "year_sensitive-1".into(),
                    title: "Example Title".into(),
                    year: Some(2007),
                    media_type: ProviderMediaType::Movie,
                    runtime: None,
                    overview: None,
                    poster_url: None,
                    provider: "year_sensitive".into(),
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
                })
            }
        }

        let provider = Arc::new(YearSensitiveProvider {
            calls: AtomicUsize::new(0),
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![provider.clone()]);

        let (meta, needs_review) = gateway
            .resolve(&parsed("Example Title", Some(2007)), &LibraryType::Movie)
            .await
            .expect("yearless retry should match");
        assert_eq!(meta.title, "Example Title");
        assert!(!needs_review);
        assert_eq!(
            provider.calls.load(Ordering::SeqCst),
            2,
            "year query + one yearless retry"
        );
    }

    #[tokio::test]
    async fn gateway_does_not_retry_when_year_query_matches() {
        let provider = Arc::new(CountingProvider {
            calls: AtomicUsize::new(0),
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![provider.clone()]);

        let result = gateway
            .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
            .await;
        assert!(result.is_ok());
        assert_eq!(
            provider.calls.load(Ordering::SeqCst),
            1,
            "a year-query match must not trigger the fallback"
        );
    }

    #[tokio::test]
    async fn gateway_single_pass_when_no_year_parsed() {
        let provider = Arc::new(CountingProvider {
            calls: AtomicUsize::new(0),
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![provider.clone()]);

        let result = gateway
            .resolve(&parsed("Example Title", None), &LibraryType::Movie)
            .await;
        assert!(result.is_ok());
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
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
    async fn gateway_skips_enricher_when_nothing_to_do() {
        struct TrackingEnricher {
            called: AtomicBool,
        }
        #[async_trait::async_trait]
        impl FieldEnricher for TrackingEnricher {
            fn name(&self) -> &'static str {
                "tracking"
            }
            fn needs_enrichment(&self, _m: &ProviderMetadata, _lt: &LibraryType) -> bool {
                // The metadata already carries everything this enricher would
                // supply (mirrors Wikipedia's overview-present skip).
                false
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
        assert!(
            !enricher.called.load(Ordering::SeqCst),
            "an enricher with nothing to do must not be paced or called"
        );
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
                    ..Default::default()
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
    async fn select_best_ambiguous_returns_ambiguous_match_error() {
        // A1: an ambiguous selection must NOT auto-pick — it surfaces as an
        // error so nothing is stored for the admin to resolve.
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
        let err = select_best(results, &parsed).expect_err("ambiguous must not pick");
        assert!(
            matches!(err, ProviderError::AmbiguousMatch(_)),
            "expected AmbiguousMatch, got {err:?}"
        );
    }

    // ── default provider + provider-id canonicalization ─────────────────────

    /// Records the raw id passed to `fetch_details` so tests can assert the
    /// gateway canonicalized a bare id before forwarding it.
    struct PrefixCanonicalizingProvider {
        last_fetched: Mutex<Option<String>>,
    }
    #[async_trait::async_trait]
    impl MatchProvider for PrefixCanonicalizingProvider {
        fn name(&self) -> &'static str {
            "prefix"
        }
        fn canonical_provider_id(&self, id: &str, library_type: &LibraryType) -> String {
            if id.starts_with("movie-") || id.starts_with("tv-") {
                return id.to_owned();
            }
            match library_type {
                LibraryType::Movie => format!("movie-{id}"),
                LibraryType::Tv => format!("tv-{id}"),
                _ => id.to_owned(),
            }
        }
        async fn search(
            &self,
            _q: &str,
            _lt: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![])
        }
        async fn fetch_details(&self, id: &str) -> Result<ProviderMetadata, ProviderError> {
            *self.last_fetched.lock().unwrap() = Some(id.to_owned());
            Ok(ProviderMetadata {
                provider_id: id.to_owned(),
                title: "Example Title".into(),
                year: Some(2010),
                media_type: ProviderMediaType::Movie,
                runtime: None,
                overview: None,
                poster_url: None,
                provider: "prefix".into(),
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
            })
        }
    }

    #[tokio::test]
    async fn gateway_default_provider_is_first_configured() {
        let gateway = Gateway::new().with_match_providers(
            LibraryType::Movie,
            vec![Arc::new(PrefixCanonicalizingProvider {
                last_fetched: Mutex::new(None),
            })],
        );
        assert_eq!(
            gateway.default_provider_for(&LibraryType::Movie),
            Some("prefix".to_owned()),
            "first-configured provider is the default"
        );
        assert_eq!(
            gateway.default_provider_for(&LibraryType::Tv),
            None,
            "unconfigured type has no default"
        );
    }

    #[tokio::test]
    async fn gateway_fetch_details_canonicalizes_bare_provider_id() {
        let provider = Arc::new(PrefixCanonicalizingProvider {
            last_fetched: Mutex::new(None),
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![provider.clone()]);

        // A bare id is canonicalized before it reaches fetch_details, and the
        // returned metadata carries the canonical scoped form (so the apply
        // path persists it that way).
        let meta = gateway
            .fetch_provider_details("prefix", "12345", &LibraryType::Movie)
            .await
            .unwrap();
        assert_eq!(
            provider.last_fetched.lock().unwrap().as_deref(),
            Some("movie-12345")
        );
        assert_eq!(meta.provider_id, "movie-12345");

        // An already-scoped id passes through untouched.
        let meta = gateway
            .fetch_provider_details("prefix", "movie-999", &LibraryType::Movie)
            .await
            .unwrap();
        assert_eq!(meta.provider_id, "movie-999");
    }
}
