//! Provider gateway — resolves metadata by walking the configured pipeline.
//!
//! Match providers are tried in order on a single year-less query, falling
//! through on `NotFound`/empty results and on `RateLimited` (which cools that
//! provider down for 60 seconds so later resolves skip it without a network
//! call). `ProviderFailure` and `InvalidCredentials` still abort the walk.
//! Ambiguous candidate lists are unioned across providers and matched by
//! cross-provider consensus, and a match is only accepted when it is
//! unambiguously correct. Field enrichers then run best-effort, so a failing
//! enricher never fails the item.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::error::{GatewayError, ProviderError};
use crate::pacing::ProviderPacerRegistry;
#[cfg(test)]
use crate::pacing::RateLimiter;
use crate::traits::{FieldEnricher, MatchProvider, RateLimit};
use crate::types::{ProviderMetadata, ProviderSearchResult};
use mariner_types::LibraryType;
use mariner_types::ParsedFilename;

/// How long a provider is skipped after returning [`ProviderError::RateLimited`].
const RATE_LIMIT_COOLDOWN: Duration = Duration::from_secs(60);

type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

fn complete_inventory(metadata: &ProviderMetadata) -> bool {
    let mut seasons = HashSet::new();
    metadata.seasons.iter().all(|season| {
        let mut episodes = HashSet::new();
        seasons.insert(season.season_number)
            && season
                .episode_count
                .is_none_or(|count| usize::try_from(count) == Ok(season.episodes.len()))
            && season.episodes.iter().all(|ep| {
                ep.season_number == season.season_number && episodes.insert(ep.episode_number)
            })
    })
}

/// Shared provider rate-limit cooldown state. Clones across hot gateway
/// rebuilds so a provider that just returned 429 stays skipped instead of
/// being retried immediately after an unrelated config change.
#[derive(Clone, Default)]
pub struct ProviderCooldownRegistry {
    cooldowns: Arc<Mutex<HashMap<&'static str, Instant>>>,
}

impl ProviderCooldownRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn is_cooling_down(&self, name: &str, now: Instant) -> bool {
        let mut cooldowns = self
            .cooldowns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match cooldowns.get(name) {
            Some(until) if *until > now => true,
            Some(_) => {
                cooldowns.remove(name);
                false
            }
            None => false,
        }
    }

    fn cool_down(&self, name: &'static str, until: Instant) {
        self.cooldowns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(name, until);
    }
}

/// The provider gateway: resolves metadata by walking the configured pipeline
/// per library type.
#[derive(Clone)]
pub struct Gateway {
    match_providers: HashMap<LibraryType, Vec<Arc<dyn MatchProvider>>>,
    field_enrichers: HashMap<LibraryType, Vec<Arc<dyn FieldEnricher>>>,
    /// Shared with the providers' own fan-out: one limiter per provider name.
    pacers: ProviderPacerRegistry,
    /// Shared provider name -> end of its rate-limit cooldown.
    cooldowns: ProviderCooldownRegistry,
    cooldown: Duration,
    clock: Clock,
}

impl Gateway {
    /// An empty gateway — register providers with the `with_*` builders.
    pub fn new() -> Self {
        Self {
            match_providers: HashMap::new(),
            field_enrichers: HashMap::new(),
            pacers: ProviderPacerRegistry::new(),
            cooldowns: ProviderCooldownRegistry::new(),
            cooldown: RATE_LIMIT_COOLDOWN,
            clock: Arc::new(Instant::now),
        }
    }

    /// Use a pacer registry created outside the gateway so the gateway and the
    /// providers' own fan-out share the same [`RateLimiter`] per provider.
    pub fn with_pacer_registry(mut self, pacers: ProviderPacerRegistry) -> Self {
        self.pacers = pacers;
        for p in self.match_providers.values().flatten() {
            self.register_pacer(p.name(), p.rate_limit());
        }
        for e in self.field_enrichers.values().flatten() {
            self.register_pacer(e.name(), e.rate_limit());
        }
        self
    }

    /// Share rate-limit cooldowns created outside the gateway so hot gateway
    /// rebuilds preserve the 60-second provider cooldown window.
    pub fn with_cooldown_registry(mut self, cooldowns: ProviderCooldownRegistry) -> Self {
        self.cooldowns = cooldowns;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// Register match providers for a library type; order matters, first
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

    /// Register field enrichers for a library type; all run after a match.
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
    /// A successful resolve is always a confident match — never a
    /// maybe-wrong pick. Ambiguous selections surface as
    /// [`GatewayError::Ambiguous`] so the item is flagged for manual resolve.
    pub async fn resolve(
        &self,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
    ) -> Result<ProviderMetadata, GatewayError> {
        self.resolve_with_language(parsed, library_type, "en").await
    }

    /// Resolve metadata with an explicit per-call content language context
    /// (the library's content language, falling back to the server metadata
    /// language). Used for provider search language and alternate-title lazy
    /// fetches.
    pub async fn resolve_with_language(
        &self,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
        language: &str,
    ) -> Result<ProviderMetadata, GatewayError> {
        let match_providers = self
            .match_providers
            .get(library_type)
            .ok_or(GatewayError::NoMatchProvider(*library_type))?;

        // The query is the bare title: appending the parsed year ("Example Title
        // 1999") pushes many titles past TMDb's relevance cutoff, so the year
        // is applied client-side during candidate selection instead.
        let query = parsed.title.clone();

        let mut metadata = self
            .walk_match_providers(match_providers, parsed, library_type, &query, language)
            .await?
            .ok_or_else(|| {
                let log_query = mariner_types::truncate_chars(&query, 200);
                tracing::info!(
                    query = %log_query,
                    "no match — all metadata providers exhausted"
                );
                GatewayError::Exhausted
            })?;

        if let Some(enrichers) = self.field_enrichers.get(library_type) {
            for enricher in enrichers {
                // Skip pacing AND calling when the enricher has nothing to do:
                // a rate-limited enricher would otherwise serialize the whole
                // pipeline at its own rate even for items it skips.
                if !enricher.needs_enrichment(&metadata, library_type) {
                    continue;
                }
                if self.is_cooling_down(enricher.name()) {
                    continue;
                }
                self.pace(enricher.name()).await;
                if let Err(e) = enricher.enrich(&mut metadata, library_type).await {
                    if matches!(e, ProviderError::RateLimited(_)) {
                        self.cool_down(enricher.name());
                    }
                    tracing::warn!(
                        enricher = enricher.name(),
                        error = %e,
                        "field enricher failed — continuing"
                    );
                }
            }
        }

        Ok(metadata)
    }

    /// Distinct match-provider names across all library types — the
    /// manual-resolve provider picker.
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

    /// The first configured match provider for a library type — the default
    /// the manual-resolve modal preselects.
    pub fn default_provider_for(&self, library_type: &LibraryType) -> Option<String> {
        self.match_providers
            .get(library_type)
            .and_then(|providers| providers.first())
            .map(|p| p.name().to_owned())
    }

    /// Raw search against one named provider (case-insensitive), returning
    /// every candidate — auto-selection is bypassed, the human picks.
    pub async fn search_provider(
        &self,
        name: &str,
        query: &str,
        library_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, GatewayError> {
        self.search_provider_with_language(name, query, library_type, "en")
            .await
    }

    /// Raw search with an explicit language context (manual resolve uses the
    /// library's resolved content language).
    pub async fn search_provider_with_language(
        &self,
        name: &str,
        query: &str,
        library_type: &LibraryType,
        language: &str,
    ) -> Result<Vec<ProviderSearchResult>, GatewayError> {
        let provider = self.find_match_provider(name, library_type)?;
        if self.is_cooling_down(provider.name()) {
            return Err(GatewayError::Exhausted);
        }
        if !provider.self_paced() {
            self.pace(provider.name()).await;
        }
        // A raw search with no hits is an empty result set, not a pipeline
        // failure: `ProviderError::NotFound` must not become `Exhausted`.
        match provider
            .search_with_language(query, library_type, language)
            .await
        {
            Ok(results) => Ok(results),
            Err(ProviderError::NotFound(_)) => Ok(Vec::new()),
            Err(ProviderError::RateLimited(_)) => {
                self.cool_down(provider.name());
                Err(GatewayError::Exhausted)
            }
            Err(error) => Err(GatewayError::from(error)),
        }
    }

    /// Fetch full details for a provider id through one named provider
    /// (case-insensitive) — the manual-resolve confirm step; the caller
    /// persists the result.
    pub async fn fetch_provider_details(
        &self,
        name: &str,
        provider_id: &str,
        library_type: &LibraryType,
    ) -> Result<ProviderMetadata, GatewayError> {
        self.fetch_provider_details_with_language(name, provider_id, library_type, "en")
            .await
    }

    /// Fetch details with an explicit language context.
    pub async fn fetch_provider_details_with_language(
        &self,
        name: &str,
        provider_id: &str,
        library_type: &LibraryType,
        language: &str,
    ) -> Result<ProviderMetadata, GatewayError> {
        self.fetch_details_for(name, provider_id, library_type, language, false)
            .await
    }

    /// Explicit Apply needs an authoritative inventory, not a partial scan.
    pub async fn fetch_replacement(
        &self,
        name: &str,
        provider_id: &str,
        library_type: &LibraryType,
        language: &str,
    ) -> Result<ProviderMetadata, GatewayError> {
        self.fetch_details_for(name, provider_id, library_type, language, true)
            .await
    }

    async fn fetch_details_for(
        &self,
        name: &str,
        provider_id: &str,
        library_type: &LibraryType,
        language: &str,
        replacement: bool,
    ) -> Result<ProviderMetadata, GatewayError> {
        let provider = self.find_match_provider(name, library_type)?;
        if self.is_cooling_down(provider.name()) {
            return Err(GatewayError::Exhausted);
        }
        if !provider.self_paced() {
            self.pace(provider.name()).await;
        }
        let canonical_id = provider.canonical_provider_id(provider_id, library_type);
        let fetched = if replacement {
            provider.fetch_replacement(&canonical_id, language).await
        } else {
            provider
                .fetch_details_with_language(&canonical_id, language)
                .await
        };
        match fetched {
            Ok(metadata)
                if replacement
                    && (metadata.provider_id != canonical_id
                        || !metadata.provider.eq_ignore_ascii_case(provider.name())
                        || metadata.title.trim().is_empty()
                        || metadata.media_type.to_string() != library_type.as_str()
                        || !complete_inventory(&metadata)) =>
            {
                Err(GatewayError::Aborted(ProviderError::ProviderFailure(
                    "provider returned an invalid or incomplete replacement".into(),
                )))
            }
            Ok(metadata) => Ok(metadata),
            Err(ProviderError::RateLimited(_)) => {
                self.cool_down(provider.name());
                Err(GatewayError::Exhausted)
            }
            Err(error @ ProviderError::NotFound(_)) => Err(GatewayError::Aborted(error)),
            Err(error) => Err(GatewayError::from(error)),
        }
    }

    /// Locate a match provider by display name (case-insensitive) among those
    /// registered for this library type.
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

    /// Try candidate alternate/translated titles lazily after primary-title
    /// selection was ambiguous. Only an exact normalized or exact-romanized
    /// title match with a compatible year (±2) is eligible; multiple matching
    /// candidates stay ambiguous (never auto-picked).
    async fn select_by_alternate_title(
        &self,
        mp: &Arc<dyn MatchProvider>,
        results: &[ProviderSearchResult],
        parsed: &ParsedFilename,
        library_type: &LibraryType,
        language: &str,
    ) -> Result<Option<SearchSelection>, ProviderError> {
        if self.is_cooling_down(mp.name()) {
            return Ok(None);
        }
        let parsed_norm = normalize_title(&parsed.title);
        let parsed_rom = romanized_key(&parsed.title);
        let mut matches: Vec<ProviderSearchResult> = Vec::new();
        for result in dedupe_by_provider_id(results.to_vec()) {
            if self.is_cooling_down(mp.name()) {
                break;
            }
            let mut titles: Vec<String> = vec![result.title.clone()];
            if !mp.self_paced() {
                self.pace(mp.name()).await;
            }
            match mp
                .fetch_alternate_titles(&result.provider_id, library_type, language)
                .await
            {
                Ok(alternates) => {
                    titles.extend(alternates.into_iter().map(|a| a.title));
                }
                Err(ProviderError::RateLimited(_)) => {
                    self.cool_down(mp.name());
                    tracing::warn!(
                        provider = mp.name(),
                        "provider rate limited fetching alternate titles — cooling down"
                    );
                    return Ok(None);
                }
                Err(error) => {
                    tracing::warn!(
                        provider = mp.name(),
                        error = %error,
                        "alternate-title fetch failed — continuing"
                    );
                }
            }
            let title_matches = titles.iter().any(|title| {
                let cand_norm = normalize_title(title);
                let cand_rom = romanized_key(title);
                cand_norm == parsed_norm
                    || parsed_rom.as_deref() == Some(cand_norm.as_str())
                    || cand_rom.as_deref() == Some(parsed_norm.as_str())
                    || (parsed_rom.is_some() && cand_rom == parsed_rom)
            });
            if title_matches && year_compatible(parsed.year, result.year).is_some() {
                matches.push(result);
            }
        }
        match matches.len() {
            0 => Ok(None),
            1 => {
                let winner = matches.remove(0);
                let needs_review = matches_review_year(parsed.year, winner.year);
                Ok(Some(SearchSelection {
                    provider_id: winner.provider_id,
                    needs_review,
                }))
            }
            _ => Err(ProviderError::AmbiguousMatch(
                "multiple alternate-title candidates".into(),
            )),
        }
    }

    /// Walk the match providers in order with a single query, returning the
    /// first confident match, or `None` when every provider falls through
    /// (`NotFound`/empty or cooling down).
    ///
    /// A provider that returns `RateLimited` is put in cooldown and skipped for
    /// the rest of the walk; later resolves skip it without a network call.
    /// When no provider yields a unique match, the candidates each provider
    /// rejected as ambiguous are unioned and a candidate returned by more than
    /// one DISTINCT provider is trusted; details are then fetched from the
    /// first provider that contributed it.
    async fn walk_match_providers(
        &self,
        match_providers: &[Arc<dyn MatchProvider>],
        parsed: &ParsedFilename,
        library_type: &LibraryType,
        query: &str,
        language: &str,
    ) -> Result<Option<ProviderMetadata>, GatewayError> {
        // Candidates `select_best` rejected as ambiguous, kept per provider
        // (deduped by provider_id) for the consensus pass.
        let mut ambiguous: Vec<(Arc<dyn MatchProvider>, Vec<ProviderSearchResult>)> = Vec::new();

        for mp in match_providers {
            if self.is_cooling_down(mp.name()) {
                tracing::info!(
                    provider = mp.name(),
                    "provider cooling down after rate limit - skipping"
                );
                continue;
            }
            if !mp.self_paced() {
                self.pace(mp.name()).await;
            }

            // The query is truncated so a hostile/typo'd one cannot balloon
            // the log line; the parsed year is passed separately to providers
            // that support a native filter.
            let log_query = mariner_types::truncate_chars(query, 200);
            tracing::info!(
                query = %log_query,
                provider = mp.name(),
                media_type = ?library_type,
                year = parsed.year,
                "metadata provider search"
            );

            let results = mp
                .search_with_filters(query, library_type, language, parsed.year)
                .await;

            match results {
                Ok(results) if !results.is_empty() => {
                    let selection = match select_best(results.clone(), parsed) {
                        Ok(selection) => Ok(selection),
                        Err(ProviderError::AmbiguousMatch(_)) => {
                            // Lazy alternate-title matching: only now do we ask
                            // the provider for each candidate's aliases and
                            // accept an exact normalized/romanized title match
                            // that survived primary-title matching.
                            match self
                                .select_by_alternate_title(
                                    mp,
                                    &results,
                                    parsed,
                                    library_type,
                                    language,
                                )
                                .await
                            {
                                Ok(Some(selection)) => Ok(selection),
                                Ok(None) => Err(ProviderError::AmbiguousMatch(
                                    "no alternate-title match".into(),
                                )),
                                Err(error) => Err(error),
                            }
                        }
                        Err(error) => Err(error),
                    };
                    match selection {
                        Ok(selection) => {
                            if !mp.self_paced() {
                                self.pace(mp.name()).await;
                            }
                            match mp
                                .fetch_details_with_language(&selection.provider_id, language)
                                .await
                            {
                                Ok(mut meta) => {
                                    meta.needs_review |= selection.needs_review;
                                    return Ok(Some(meta));
                                }
                                Err(ProviderError::RateLimited(_)) => {
                                    self.cool_down(mp.name());
                                    tracing::warn!(
                                        provider = mp.name(),
                                        "provider rate limited fetching details - cooling down"
                                    );
                                    continue;
                                }
                                Err(e) => return Err(GatewayError::from(e)),
                            }
                        }
                        // Ambiguous — do NOT auto-pick. Keep the candidates for the
                        // consensus pass: another provider may agree on one of them
                        // or return a cleaner unique match.
                        Err(ProviderError::AmbiguousMatch(_)) => {
                            ambiguous.push((mp.clone(), dedupe_by_provider_id(results)));
                        }
                        Err(e) => return Err(GatewayError::from(e)),
                    }
                }
                Ok(_) | Err(ProviderError::NotFound(_)) => continue,
                Err(ProviderError::RateLimited(_)) => {
                    self.cool_down(mp.name());
                    tracing::warn!(
                        provider = mp.name(),
                        "provider rate limited - cooling down and falling through"
                    );
                    continue;
                }
                Err(e) => return Err(GatewayError::from(e)),
            }
        }

        // No provider produced a confident match — look for cross-provider
        // agreement among the ambiguous candidates. Group by (title, year)
        // first: same title AND year is the strongest signal. If that yields
        // anything other than exactly one consensus candidate, retry
        // title-only — providers disagree on dates more than on titles.
        if !ambiguous.is_empty() {
            match consensus_match(&ambiguous, true) {
                ConsensusOutcome::Match(contributors) => {
                    let meta = self.fetch_consensus_details(contributors, language).await?;
                    return Ok(Some(meta));
                }
                ConsensusOutcome::Multiple | ConsensusOutcome::None => {
                    match consensus_match(&ambiguous, false) {
                        ConsensusOutcome::Match(contributors) => {
                            let meta = self.fetch_consensus_details(contributors, language).await?;
                            return Ok(Some(meta));
                        }
                        ConsensusOutcome::Multiple | ConsensusOutcome::None => {
                            return Err(GatewayError::Ambiguous);
                        }
                    }
                }
            }
        }

        Ok(None)
    }

    /// Fetch details for a consensus-matched candidate, trying each provider
    /// that contributed it. Provider-scoped ids are not interchangeable — each
    /// contributor is called with the id IT returned — so a transient failure
    /// from the first contributor does not lose the match.
    async fn fetch_consensus_details(
        &self,
        contributors: Vec<(Arc<dyn MatchProvider>, String)>,
        language: &str,
    ) -> Result<ProviderMetadata, GatewayError> {
        let mut last_err: Option<GatewayError> = None;
        for (provider, provider_id) in contributors {
            if self.is_cooling_down(provider.name()) {
                continue;
            }
            if !provider.self_paced() {
                self.pace(provider.name()).await;
            }
            match provider
                .fetch_details_with_language(&provider_id, language)
                .await
            {
                Ok(meta) => return Ok(meta),
                Err(ProviderError::RateLimited(_)) => {
                    self.cool_down(provider.name());
                    tracing::warn!(
                        provider = provider.name(),
                        "provider rate limited fetching consensus details - cooling down"
                    );
                }
                Err(e) => last_err = Some(GatewayError::from(e)),
            }
        }
        Err(last_err.unwrap_or(GatewayError::Exhausted))
    }

    fn register_pacer(&self, name: &'static str, limit: Option<RateLimit>) {
        if let Some(limit) = limit {
            self.pacers.register(name, &limit);
        }
    }

    async fn pace(&self, name: &str) {
        if let Some(pacer) = self.pacers.get(name) {
            pacer.acquire().await;
        }
    }

    fn is_cooling_down(&self, name: &str) -> bool {
        self.cooldowns.is_cooling_down(name, (self.clock)())
    }

    fn cool_down(&self, name: &'static str) {
        let until = (self.clock)() + self.cooldown;
        self.cooldowns.cool_down(name, until);
    }

    #[cfg(test)]
    pub(crate) fn pacer_for(&self, name: &str) -> Option<Arc<RateLimiter>> {
        self.pacers.get(name)
    }
}

impl Default for Gateway {
    fn default() -> Self {
        Self::new()
    }
}

struct SearchSelection {
    provider_id: String,
    /// Exact title match accepted with a ±1–2 year discrepancy.
    needs_review: bool,
}

impl std::fmt::Debug for SearchSelection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchSelection")
            .field("provider_id", &self.provider_id)
            .finish()
    }
}

/// Select the best result from a search, tracking ambiguity.
///
/// The first step yielding exactly one candidate wins: dedupe by
/// `provider_id`, a unique year match, then a unique exact-title match.
/// Anything else is ambiguous and never auto-picked.
fn select_best(
    results: Vec<ProviderSearchResult>,
    parsed: &ParsedFilename,
) -> Result<SearchSelection, ProviderError> {
    let results = dedupe_by_provider_id(results);

    if results.is_empty() {
        return Err(ProviderError::NotFound(
            "search returned empty results (provider contract violation)".into(),
        ));
    }

    if results.len() == 1 {
        let Some(review) = year_compatible(parsed.year, results[0].year) else {
            return Err(ProviderError::AmbiguousMatch(format!(
                "single candidate '{}' has an incompatible year",
                results[0].title
            )));
        };
        return Ok(SearchSelection {
            provider_id: results[0].provider_id.clone(),
            needs_review: review,
        });
    }

    let parsed_title = normalize_title(&parsed.title);

    // A unique year match across ALL results is tried before the exact-title
    // set: TVDb suffixes US editions ("Example Title (US)"), so the exact-title
    // set can contain only the wrong edition while the year is unique.
    if let Some(parsed_year) = parsed.year {
        let year_matches: Vec<&ProviderSearchResult> = results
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

    // Exact-title set: candidates whose normalized title equals the parsed one.
    let exact: Vec<&ProviderSearchResult> = results
        .iter()
        .filter(|r| normalize_title(&r.title) == parsed_title)
        .collect();

    if exact.len() == 1 {
        let Some(needs_review) = year_compatible(parsed.year, exact[0].year) else {
            return Err(ProviderError::AmbiguousMatch(format!(
                "exact-title candidate '{}' has an incompatible year",
                exact[0].title
            )));
        };
        return Ok(SearchSelection {
            provider_id: exact[0].provider_id.clone(),
            needs_review,
        });
    }

    // Could not disambiguate — never present a maybe-wrong match as correct.
    // The caller surfaces Ambiguous (or feeds the consensus pass) and stores
    // nothing; the admin resolves it.
    Err(ProviderError::AmbiguousMatch(format!(
        "{} candidates for '{}', none uniquely selectable",
        results.len(),
        parsed.title
    )))
}

/// Lowercase, turn non-alphanumerics into spaces, collapse whitespace and trim
/// ("Example.Title: Reloaded" → "example title reloaded"). Shared with the health
/// page's extras folder matcher.
pub fn normalize_title(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<&str>>()
        .join(" ")
}

/// Year compatibility for title-matched candidates: equal or missing is a
/// normal match, a 1–2 year difference is accepted but flagged review, and
/// larger differences are rejected.
fn year_compatible(parsed_year: Option<i64>, candidate_year: Option<i64>) -> Option<bool> {
    match (parsed_year, candidate_year) {
        (Some(p), Some(c)) => {
            let diff = (p - c).abs();
            if diff <= 2 { Some(diff > 0) } else { None }
        }
        _ => Some(false),
    }
}

fn matches_review_year(parsed_year: Option<i64>, candidate_year: Option<i64>) -> bool {
    year_compatible(parsed_year, candidate_year).unwrap_or(false)
}

/// Normalized romanization key for cross-script equality. `None` when the
/// input contains no non-Latin script or romanizes to nothing.
fn romanized_key(title: &str) -> Option<String> {
    if !mariner_types::has_non_latin_script(title) {
        return None;
    }
    let romanized = mariner_types::normalize_name(&mariner_types::romanize_checked(title)?);
    (!romanized.is_empty()).then_some(romanized)
}

/// Remove duplicate results sharing a `provider_id`, keeping the first —
/// search endpoints can return the same entry twice.
fn dedupe_by_provider_id(results: Vec<ProviderSearchResult>) -> Vec<ProviderSearchResult> {
    let mut seen = HashSet::new();
    results
        .into_iter()
        .filter(|r| seen.insert(r.provider_id.clone()))
        .collect()
}

/// Outcome of the cross-provider consensus pass.
enum ConsensusOutcome {
    /// Exactly one candidate group spanned more than one distinct provider —
    /// carries every contributing `(provider, candidate-id)` pair so details
    /// can be fetched from each contributor's OWN candidate id, since provider
    /// ids are not interchangeable.
    Match(Vec<(Arc<dyn MatchProvider>, String)>),
    None,
    Multiple,
}

/// A group of candidates sharing a `(normalized title, year)` key, tracking
/// which distinct providers contributed.
struct ConsensusGroup {
    /// The contributing `(provider, provider_id)` pairs in walk order — the
    /// first is the details-fetch default, the rest are fallbacks.
    contributors: Vec<(Arc<dyn MatchProvider>, String)>,
}

/// Look for cross-provider agreement among the candidate lists each provider
/// rejected as ambiguous. Candidates are grouped by `(normalized_title, year)`
/// when `include_year`, else by title alone; a group is a consensus candidate
/// when more than one DISTINCT provider landed in it.
fn consensus_match(
    ambiguous: &[(Arc<dyn MatchProvider>, Vec<ProviderSearchResult>)],
    include_year: bool,
) -> ConsensusOutcome {
    let mut groups: HashMap<(String, Option<i64>), ConsensusGroup> = HashMap::new();
    for (provider, results) in ambiguous {
        for result in results {
            let title = normalize_title(&result.title);
            let year = if include_year { result.year } else { None };
            match groups.entry((title, year)) {
                Entry::Occupied(mut entry) => {
                    if !entry
                        .get()
                        .contributors
                        .iter()
                        .any(|(p, _)| p.name() == provider.name())
                    {
                        entry
                            .get_mut()
                            .contributors
                            .push((provider.clone(), result.provider_id.clone()));
                    }
                }
                Entry::Vacant(entry) => {
                    entry.insert(ConsensusGroup {
                        contributors: vec![(provider.clone(), result.provider_id.clone())],
                    });
                }
            }
        }
    }

    let mut winner: Option<Vec<(Arc<dyn MatchProvider>, String)>> = None;
    for group in groups.into_values() {
        if group.contributors.len() <= 1 {
            continue;
        }
        if winner.is_some() {
            return ConsensusOutcome::Multiple;
        }
        winner = Some(group.contributors);
    }
    match winner {
        Some(contributors) => ConsensusOutcome::Match(contributors),
        None => ConsensusOutcome::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{NotFoundProvider, StubProvider};
    use crate::types::ProviderMediaType;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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

    #[tokio::test]
    async fn named_provider_search_returns_empty_on_not_found() {
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![stub_not_found()]);
        let results = gateway
            .search_provider("not_found", "no such title", &LibraryType::Movie)
            .await
            .expect("a no-hit search is not a gateway failure");
        assert!(results.is_empty());
    }

    #[tokio::test]
    async fn gateway_falls_through_on_not_found() {
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_not_found(), stub_match()]);
        let meta = gateway
            .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
            .await
            .unwrap();
        assert_eq!(meta.title, "Example Title");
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

    /// Always matches; counts search calls so tests can assert how many query
    /// passes ran.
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
                poster_url: None,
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
    async fn gateway_sends_single_yearless_query_even_when_year_parsed() {
        // Regression: the parsed year is NEVER appended to the search query —
        // "Example Title 2007" 404s on TMDb while the bare title matches. The
        // provider must see exactly one call; the year is applied client-side.
        struct YearSensitiveProvider {
            queries: Mutex<Vec<String>>,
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
                self.queries.lock().unwrap().push(query.to_owned());
                Ok(vec![ProviderSearchResult {
                    provider_id: "year_sensitive-1".into(),
                    title: "Example Title".into(),
                    year: Some(2007),
                    media_type: ProviderMediaType::Movie,
                    poster_url: None,
                }])
            }
            async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "year_sensitive-1".into(),
                    title: "Example Title".into(),
                    year: Some(2007),
                    media_type: ProviderMediaType::Movie,
                    ..Default::default()
                })
            }
        }

        let provider = Arc::new(YearSensitiveProvider {
            queries: Mutex::new(vec![]),
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![provider.clone()]);

        let meta = gateway
            .resolve(&parsed("Example Title", Some(2007)), &LibraryType::Movie)
            .await
            .expect("yearless query should match");
        assert_eq!(meta.title, "Example Title");
        let queries = provider.queries.lock().unwrap();
        assert_eq!(
            queries.len(),
            1,
            "exactly one query — no year query, no yearless retry"
        );
        assert_eq!(
            queries[0], "Example Title",
            "the parsed year is never appended to the search query"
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

    struct CountingRateLimitedProvider {
        name: &'static str,
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl MatchProvider for CountingRateLimitedProvider {
        fn name(&self) -> &'static str {
            self.name
        }
        async fn search(
            &self,
            _q: &str,
            _lt: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(ProviderError::RateLimited("slow down".into()))
        }
        async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn gateway_falls_through_on_rate_limited_and_cools_provider() {
        let rate_limited = Arc::new(CountingRateLimitedProvider {
            name: "ratelimited",
            calls: AtomicUsize::new(0),
        });
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![rate_limited.clone(), stub_match()]);

        let meta = gateway
            .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
            .await
            .expect("second provider should match after the first is rate limited");
        assert_eq!(meta.title, "Example Title");
        assert_eq!(rate_limited.calls.load(Ordering::SeqCst), 1);
        assert!(gateway.is_cooling_down("ratelimited"));

        let again = gateway
            .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
            .await
            .expect("cooled provider should be skipped, not abort");
        assert_eq!(again.title, "Example Title");
        assert_eq!(
            rate_limited.calls.load(Ordering::SeqCst),
            1,
            "a cooled provider must be skipped without a network call"
        );
    }

    #[tokio::test]
    async fn gateway_returns_exhausted_when_every_provider_is_cooled() {
        let rate_limited = Arc::new(CountingRateLimitedProvider {
            name: "ratelimited",
            calls: AtomicUsize::new(0),
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![rate_limited.clone()]);

        let first = gateway
            .resolve(&parsed("test", None), &LibraryType::Movie)
            .await;
        assert!(matches!(first, Err(GatewayError::Exhausted)));
        let second = gateway
            .resolve(&parsed("test", None), &LibraryType::Movie)
            .await;
        assert!(matches!(second, Err(GatewayError::Exhausted)));
        assert_eq!(
            rate_limited.calls.load(Ordering::SeqCst),
            1,
            "the second resolve must skip the cooled provider"
        );
    }

    #[tokio::test]
    async fn gateway_provider_available_again_after_cooldown() {
        struct RecoveringProvider {
            calls: AtomicUsize,
        }
        #[async_trait::async_trait]
        impl MatchProvider for RecoveringProvider {
            fn name(&self) -> &'static str {
                "recovering"
            }
            async fn search(
                &self,
                _q: &str,
                _lt: &LibraryType,
            ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
                let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
                if call == 1 {
                    return Err(ProviderError::RateLimited("slow down".into()));
                }
                Ok(vec![ProviderSearchResult {
                    provider_id: "recovering-1".into(),
                    title: "Recovered Title".into(),
                    year: Some(2010),
                    media_type: ProviderMediaType::Movie,
                    poster_url: None,
                }])
            }
            async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "recovering-1".into(),
                    title: "Recovered Title".into(),
                    year: Some(2010),
                    media_type: ProviderMediaType::Movie,
                    provider: "recovering".into(),
                    ..Default::default()
                })
            }
        }

        let now = Arc::new(Mutex::new(Instant::now()));
        let clock_now = now.clone();
        let recovering = Arc::new(RecoveringProvider {
            calls: AtomicUsize::new(0),
        });
        let gateway = Gateway::new()
            .with_clock(Arc::new(move || *clock_now.lock().unwrap()))
            .with_match_providers(LibraryType::Movie, vec![recovering.clone(), stub_match()]);

        let first = gateway
            .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
            .await
            .expect("fallback should match while the first provider is limited");
        assert_eq!(first.title, "Example Title");
        assert_eq!(recovering.calls.load(Ordering::SeqCst), 1);

        let during = gateway
            .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
            .await
            .expect("fallback should match during cooldown");
        assert_eq!(during.title, "Example Title");
        assert_eq!(recovering.calls.load(Ordering::SeqCst), 1);

        *now.lock().unwrap() += Duration::from_secs(61);

        let after = gateway
            .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
            .await
            .expect("recovered provider should match after cooldown");
        assert_eq!(after.title, "Recovered Title");
        assert_eq!(recovering.calls.load(Ordering::SeqCst), 2);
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
                // Nothing to supply (mirrors Wikipedia's overview-present skip).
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
        // No overview from the match provider, so the enricher's fill path
        // runs; the fields the match provider did set must stay untouched.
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
                    poster_url: None,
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
                Ok(())
            }
        }

        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![Arc::new(NoOverviewProvider)])
            .with_field_enrichers(LibraryType::Movie, vec![Arc::new(FillingEnricher)]);

        let meta = gateway
            .resolve(&parsed("Test Movie", Some(2020)), &LibraryType::Movie)
            .await
            .unwrap();

        // Match provider set the title — enricher must not overwrite it.
        assert_eq!(meta.title, "Test Movie");
        assert_eq!(meta.overview.as_deref(), Some("enriched overview"));
    }

    #[tokio::test]
    async fn select_best_single_result_is_auto_selected() {
        let results = vec![ProviderSearchResult {
            provider_id: "stub-movie-example_title".into(),
            title: "Example Title".into(),
            year: Some(2010),
            media_type: ProviderMediaType::Movie,
            poster_url: None,
        }];
        let parsed = parsed("Example Title", Some(2010));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "stub-movie-example_title");
    }

    #[tokio::test]
    async fn select_best_year_disambiguation_picks_correct_year() {
        // Several exact-title candidates, exactly one with the parsed year —
        // that one wins (franchise remakes share a title; the year disambiguates).
        let results = vec![
            ProviderSearchResult {
                provider_id: "original".into(),
                title: "Movie".into(),
                year: Some(1999),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
            ProviderSearchResult {
                provider_id: "remake".into(),
                title: "Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
            ProviderSearchResult {
                provider_id: "reboot".into(),
                title: "Movie".into(),
                year: Some(2021),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
        ];
        let parsed = parsed("Movie", Some(1999));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "original");
    }

    #[tokio::test]
    async fn select_best_year_across_all_picks_when_no_exact_title() {
        // No exact-title match (the parsed title is a fragment the provider
        // expands), but exactly one candidate has the parsed year.
        let results = vec![
            ProviderSearchResult {
                provider_id: "reloaded".into(),
                title: "Example Title Reloaded".into(),
                year: Some(2003),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
            ProviderSearchResult {
                provider_id: "matrix".into(),
                title: "Example Title".into(),
                year: Some(1999),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
            ProviderSearchResult {
                provider_id: "revolutions".into(),
                title: "Example Title Revolutions".into(),
                year: Some(2003),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
        ];
        let parsed = parsed("Example Title", Some(1999));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "matrix");
    }

    #[tokio::test]
    async fn select_best_year_across_all_beats_unique_exact_title() {
        // Regression: TVDb suffixes US editions "Example Title (US)" while the UK
        // original holds the bare title, so the exact-title set can contain
        // only the WRONG edition. The unique year across ALL results must win,
        // or a 2005 file matches the 2001 UK original.
        let results = vec![
            ProviderSearchResult {
                provider_id: "uk-original".into(),
                title: "Example Title".into(),
                year: Some(2001),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
            ProviderSearchResult {
                provider_id: "us-edition".into(),
                title: "Example Title (US)".into(),
                year: Some(2005),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
        ];
        let parsed = parsed("Example Title", Some(2005));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "us-edition");
    }

    #[tokio::test]
    async fn select_best_exact_title_unique_picks_despite_non_exact_candidates() {
        // One exact-title match wins even when the provider also returned
        // sequels/prequels with different titles.
        let results = vec![
            ProviderSearchResult {
                provider_id: "sequel".into(),
                title: "Movie 2".into(),
                year: Some(2023),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
            ProviderSearchResult {
                provider_id: "prequel".into(),
                title: "Movie 0".into(),
                year: Some(2001),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
            ProviderSearchResult {
                provider_id: "exact".into(),
                title: "Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
        ];
        let parsed = parsed("Movie", Some(2020));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "exact");
    }

    #[tokio::test]
    async fn select_best_dedupes_results_by_provider_id() {
        // Search endpoints can return the same entry twice — dedupe first.
        let results = vec![
            ProviderSearchResult {
                provider_id: "dup".into(),
                title: "Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
            ProviderSearchResult {
                provider_id: "dup".into(),
                title: "Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
        ];
        let parsed = parsed("Movie", Some(2020));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "dup");
    }

    #[tokio::test]
    async fn select_best_ambiguous_returns_ambiguous_match_error() {
        // An ambiguous selection must NOT auto-pick — it surfaces as an error
        // so nothing is stored until the admin resolves it.
        let results = vec![
            ProviderSearchResult {
                provider_id: "a".into(),
                title: "Movie".into(),
                year: None,
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
            ProviderSearchResult {
                provider_id: "b".into(),
                title: "Movie".into(),
                year: None,
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            },
        ];
        let parsed = parsed("Movie", None);
        let err = select_best(results, &parsed).expect_err("ambiguous must not pick");
        assert!(
            matches!(err, ProviderError::AmbiguousMatch(_)),
            "expected AmbiguousMatch, got {err:?}"
        );
    }

    /// Returns ambiguous candidates for any query (two same-title entries) and
    /// records which ids were fetched via `fetch_details`.
    struct AmbiguousProvider {
        name: &'static str,
        fetched_ids: Mutex<Vec<String>>,
        candidates: Vec<(String, String, Option<i64>)>,
    }
    #[async_trait::async_trait]
    impl MatchProvider for AmbiguousProvider {
        fn name(&self) -> &'static str {
            self.name
        }
        async fn search(
            &self,
            _q: &str,
            _lt: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(self
                .candidates
                .iter()
                .map(|(id, title, year)| ProviderSearchResult {
                    provider_id: id.clone(),
                    title: title.clone(),
                    year: *year,
                    media_type: ProviderMediaType::Movie,
                    poster_url: None,
                })
                .collect())
        }
        async fn fetch_details(&self, id: &str) -> Result<ProviderMetadata, ProviderError> {
            self.fetched_ids.lock().unwrap().push(id.to_owned());
            Ok(ProviderMetadata {
                provider_id: id.to_owned(),
                title: "Shared Title".into(),
                year: None,
                media_type: ProviderMediaType::Movie,
                ..Default::default()
            })
        }
    }

    #[tokio::test]
    async fn gateway_consensus_matches_candidate_shared_across_providers() {
        // Both providers are ambiguous; exactly one candidate appears in BOTH,
        // so consensus matches it and details come from the first contributor.
        let a = Arc::new(AmbiguousProvider {
            name: "amb_a",
            fetched_ids: Mutex::new(vec![]),
            candidates: vec![
                ("a-s1".into(), "Shared Title".into(), None),
                ("a-s2".into(), "Shared Title".into(), None),
                ("a-only".into(), "A Only".into(), None),
            ],
        });
        let b = Arc::new(AmbiguousProvider {
            name: "amb_b",
            fetched_ids: Mutex::new(vec![]),
            candidates: vec![
                ("b-s1".into(), "Shared Title".into(), None),
                ("b-s2".into(), "Shared Title".into(), None),
                ("b-only".into(), "B Only".into(), None),
            ],
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![a.clone(), b.clone()]);

        let meta = gateway
            .resolve(&parsed("Shared Title", None), &LibraryType::Movie)
            .await
            .expect("consensus should match the candidate both providers returned");
        assert_eq!(meta.provider_id, "a-s1");
        assert_eq!(
            a.fetched_ids.lock().unwrap().as_slice(),
            ["a-s1".to_owned()],
            "details fetched from the first contributing provider"
        );
        assert!(
            b.fetched_ids.lock().unwrap().is_empty(),
            "second provider must not be fetched once consensus matched"
        );
    }

    /// Like [`AmbiguousProvider`] but fails `fetch_details` for ids in `fail_on`,
    /// exercising the consensus details-fallback.
    struct FlakyAmbiguousProvider {
        name: &'static str,
        fetched_ids: Mutex<Vec<String>>,
        candidates: Vec<(String, String, Option<i64>)>,
        fail_on: Vec<String>,
    }
    #[async_trait::async_trait]
    impl MatchProvider for FlakyAmbiguousProvider {
        fn name(&self) -> &'static str {
            self.name
        }
        async fn search(
            &self,
            _q: &str,
            _lt: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(self
                .candidates
                .iter()
                .map(|(id, title, year)| ProviderSearchResult {
                    provider_id: id.clone(),
                    title: title.clone(),
                    year: *year,
                    media_type: ProviderMediaType::Movie,
                    poster_url: None,
                })
                .collect())
        }
        async fn fetch_details(&self, id: &str) -> Result<ProviderMetadata, ProviderError> {
            self.fetched_ids.lock().unwrap().push(id.to_owned());
            if self.fail_on.iter().any(|f| f == id) {
                return Err(ProviderError::ProviderFailure(
                    "transient upstream failure".into(),
                ));
            }
            Ok(ProviderMetadata {
                provider_id: id.to_owned(),
                title: "Shared Title".into(),
                year: None,
                media_type: ProviderMediaType::Movie,
                ..Default::default()
            })
        }
    }

    #[tokio::test]
    async fn gateway_consensus_falls_back_to_next_contributor_when_first_details_fail() {
        // The first contributor's fetch_details fails transiently — the resolve
        // must not abort; the second agreeing provider is tried with ITS OWN id.
        let a = Arc::new(FlakyAmbiguousProvider {
            name: "flaky_a",
            fetched_ids: Mutex::new(vec![]),
            candidates: vec![
                ("a-s1".into(), "Shared Title".into(), None),
                ("a-s2".into(), "Shared Title".into(), None),
            ],
            fail_on: vec!["a-s1".into()],
        });
        let b = Arc::new(AmbiguousProvider {
            name: "amb_b",
            fetched_ids: Mutex::new(vec![]),
            candidates: vec![
                ("b-s1".into(), "Shared Title".into(), None),
                ("b-s2".into(), "Shared Title".into(), None),
            ],
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![a.clone(), b.clone()]);

        let meta = gateway
            .resolve(&parsed("Shared Title", None), &LibraryType::Movie)
            .await
            .expect("consensus must try the second contributor after the first fails");
        assert_eq!(
            meta.provider_id, "b-s1",
            "details come from the second contributor's own candidate id"
        );
        assert_eq!(a.fetched_ids.lock().unwrap().as_slice(), ["a-s1"]);
        assert_eq!(b.fetched_ids.lock().unwrap().as_slice(), ["b-s1"]);
    }

    #[tokio::test]
    async fn gateway_consensus_yearless_fallback_rescues_multiple_year_groups() {
        // The year pass splits one title into several (title, year) groups when
        // both catalogs carry it at different years (e.g. both Ghostbusters
        // 1984 + 2016, with no parsed year). Multiple groups → retry title-only,
        // which collapses them into one title seen in both providers.
        let a = Arc::new(AmbiguousProvider {
            name: "amb_a",
            fetched_ids: Mutex::new(vec![]),
            candidates: vec![
                ("a-1984".into(), "Ghostbusters".into(), Some(1984)),
                ("a-2016".into(), "Ghostbusters".into(), Some(2016)),
            ],
        });
        let b = Arc::new(AmbiguousProvider {
            name: "amb_b",
            fetched_ids: Mutex::new(vec![]),
            candidates: vec![
                ("b-1984".into(), "Ghostbusters".into(), Some(1984)),
                ("b-2016".into(), "Ghostbusters".into(), Some(2016)),
            ],
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![a.clone(), b.clone()]);

        let meta = gateway
            .resolve(&parsed("Ghostbusters", None), &LibraryType::Movie)
            .await
            .expect("title-only consensus must rescue the multiple year-group case");
        assert_eq!(
            meta.provider_id, "a-1984",
            "the first contributing candidate of the title group is fetched"
        );
        assert_eq!(a.fetched_ids.lock().unwrap().as_slice(), ["a-1984"]);
        assert!(
            b.fetched_ids.lock().unwrap().is_empty(),
            "first contributor wins once the title-only pass matched"
        );
    }

    #[tokio::test]
    async fn gateway_consensus_with_no_agreement_is_ambiguous() {
        // Nothing shared by two providers under (title, year) or title alone →
        // Ambiguous, never auto-picked.
        let a = Arc::new(AmbiguousProvider {
            name: "amb_a",
            fetched_ids: Mutex::new(vec![]),
            candidates: vec![
                ("a-1".into(), "Alpha".into(), None),
                ("a-2".into(), "Alpha".into(), None),
            ],
        });
        let b = Arc::new(AmbiguousProvider {
            name: "amb_b",
            fetched_ids: Mutex::new(vec![]),
            candidates: vec![
                ("b-1".into(), "Beta".into(), None),
                ("b-2".into(), "Beta".into(), None),
            ],
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![a.clone(), b.clone()]);

        let result = gateway
            .resolve(&parsed("Alpha", None), &LibraryType::Movie)
            .await;
        assert!(matches!(result, Err(GatewayError::Ambiguous)));
        assert!(a.fetched_ids.lock().unwrap().is_empty());
        assert!(b.fetched_ids.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn gateway_consensus_never_fires_with_single_provider() {
        // One ambiguous provider has no cross-provider agreement to find, so
        // the resolve stays ambiguous rather than picking.
        let a = Arc::new(AmbiguousProvider {
            name: "amb_a",
            fetched_ids: Mutex::new(vec![]),
            candidates: vec![
                ("a-1".into(), "Movie".into(), None),
                ("a-2".into(), "Movie".into(), None),
            ],
        });
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![a.clone()]);

        let result = gateway
            .resolve(&parsed("Movie", None), &LibraryType::Movie)
            .await;
        assert!(matches!(result, Err(GatewayError::Ambiguous)));
        assert!(a.fetched_ids.lock().unwrap().is_empty());
    }

    /// Records the raw id passed to `fetch_details`, so tests can assert the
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

        // A bare id is canonicalized before fetch_details, and the returned
        // metadata carries the canonical scoped form so the apply path
        // persists it that way.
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

    struct SelfPacedProvider;

    #[async_trait::async_trait]
    impl MatchProvider for SelfPacedProvider {
        fn name(&self) -> &'static str {
            "self_paced"
        }

        fn rate_limit(&self) -> Option<RateLimit> {
            Some(RateLimit {
                requests: 1,
                window: Duration::from_millis(500),
                source: "test",
            })
        }

        fn self_paced(&self) -> bool {
            true
        }

        async fn search(
            &self,
            _q: &str,
            _lt: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![ProviderSearchResult {
                provider_id: "self-1".into(),
                title: "Example Title".into(),
                year: Some(2010),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            }])
        }

        async fn fetch_details(&self, id: &str) -> Result<ProviderMetadata, ProviderError> {
            Ok(ProviderMetadata {
                provider_id: id.into(),
                title: "Example Title".into(),
                year: Some(2010),
                media_type: ProviderMediaType::Movie,
                provider: "self_paced".into(),
                ..Default::default()
            })
        }
    }

    #[tokio::test]
    async fn gateway_skips_pacing_for_self_paced_providers() {
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![Arc::new(SelfPacedProvider)]);
        let start = tokio::time::Instant::now();
        for _ in 0..2 {
            gateway
                .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
                .await
                .expect("resolve succeeds");
        }
        assert!(
            start.elapsed() < Duration::from_millis(250),
            "gateway must not double-pace a self-paced provider"
        );
    }

    struct RateLimitedEnricher {
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl FieldEnricher for RateLimitedEnricher {
        fn name(&self) -> &'static str {
            "limited_enricher"
        }

        async fn enrich(
            &self,
            _m: &mut ProviderMetadata,
            _lt: &LibraryType,
        ) -> Result<(), ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(ProviderError::RateLimited("slow down".into()))
        }
    }

    #[tokio::test]
    async fn gateway_cools_down_rate_limited_field_enricher() {
        let enricher = Arc::new(RateLimitedEnricher {
            calls: AtomicUsize::new(0),
        });
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_match()])
            .with_field_enrichers(LibraryType::Movie, vec![enricher.clone()]);
        for _ in 0..2 {
            gateway
                .resolve(&parsed("Example Title", Some(2010)), &LibraryType::Movie)
                .await
                .expect("match still succeeds");
        }
        assert_eq!(
            enricher.calls.load(Ordering::SeqCst),
            1,
            "a rate-limited enricher is skipped during cooldown"
        );
    }

    #[tokio::test]
    async fn gateway_search_provider_cools_down_after_rate_limit() {
        let provider = Arc::new(CountingRateLimitedProvider {
            name: "ratelimited",
            calls: AtomicUsize::new(0),
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![provider.clone()]);
        for _ in 0..2 {
            let result = gateway
                .search_provider("ratelimited", "query", &LibraryType::Movie)
                .await;
            assert!(matches!(result, Err(GatewayError::Exhausted)));
        }
        assert_eq!(
            provider.calls.load(Ordering::SeqCst),
            1,
            "cooldown skips the network call on the second search"
        );
    }

    struct RateLimitedAmbiguousProvider {
        name: &'static str,
        fetched_ids: Mutex<Vec<String>>,
        candidates: Vec<(String, String, Option<i64>)>,
    }

    #[async_trait::async_trait]
    impl MatchProvider for RateLimitedAmbiguousProvider {
        fn name(&self) -> &'static str {
            self.name
        }

        async fn search(
            &self,
            _q: &str,
            _lt: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(self
                .candidates
                .iter()
                .map(|(id, title, year)| ProviderSearchResult {
                    provider_id: id.clone(),
                    title: title.clone(),
                    year: *year,
                    media_type: ProviderMediaType::Movie,
                    poster_url: None,
                })
                .collect())
        }

        async fn fetch_details(&self, id: &str) -> Result<ProviderMetadata, ProviderError> {
            self.fetched_ids.lock().unwrap().push(id.to_owned());
            Err(ProviderError::RateLimited("slow down".into()))
        }
    }

    #[tokio::test]
    async fn shared_cooldown_registry_survives_gateway_recreation() {
        let cooldowns = ProviderCooldownRegistry::new();
        let first = Arc::new(CountingRateLimitedProvider {
            name: "ratelimited",
            calls: AtomicUsize::new(0),
        });
        let gateway = Gateway::new()
            .with_cooldown_registry(cooldowns.clone())
            .with_match_providers(LibraryType::Movie, vec![first.clone()]);
        let result = gateway
            .search_provider("ratelimited", "query", &LibraryType::Movie)
            .await;
        assert!(matches!(result, Err(GatewayError::Exhausted)));
        assert_eq!(first.calls.load(Ordering::SeqCst), 1);
        assert!(gateway.is_cooling_down("ratelimited"));

        let after_rebuild = Arc::new(CountingRateLimitedProvider {
            name: "ratelimited",
            calls: AtomicUsize::new(0),
        });
        let rebuilt = Gateway::new()
            .with_cooldown_registry(cooldowns)
            .with_match_providers(LibraryType::Movie, vec![after_rebuild.clone()]);
        let result = rebuilt
            .search_provider("ratelimited", "query", &LibraryType::Movie)
            .await;
        assert!(matches!(result, Err(GatewayError::Exhausted)));
        assert_eq!(
            after_rebuild.calls.load(Ordering::SeqCst),
            0,
            "a rebuilt gateway must honor the shared cooldown"
        );
        assert!(rebuilt.is_cooling_down("ratelimited"));
    }

    #[tokio::test]
    async fn gateway_consensus_details_falls_back_after_rate_limit() {
        let a = Arc::new(RateLimitedAmbiguousProvider {
            name: "limited_a",
            fetched_ids: Mutex::new(vec![]),
            candidates: vec![
                ("a-s1".into(), "Shared Title".into(), None),
                ("a-s2".into(), "Shared Title".into(), None),
            ],
        });
        let b = Arc::new(AmbiguousProvider {
            name: "amb_b",
            fetched_ids: Mutex::new(vec![]),
            candidates: vec![
                ("b-s1".into(), "Shared Title".into(), None),
                ("b-s2".into(), "Shared Title".into(), None),
            ],
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![a.clone(), b.clone()]);
        let meta = gateway
            .resolve(&parsed("Shared Title", None), &LibraryType::Movie)
            .await
            .expect("second contributor details should win after a rate-limited first");
        assert_eq!(meta.provider_id, "b-s1");
        assert!(gateway.is_cooling_down("limited_a"));
        assert_eq!(b.fetched_ids.lock().unwrap().as_slice(), ["b-s1"]);
    }
    struct AliasProvider {
        results: Vec<ProviderSearchResult>,
        aliases: HashMap<String, Vec<crate::types::ProviderAlternateTitle>>,
    }

    #[async_trait::async_trait]
    impl MatchProvider for AliasProvider {
        fn name(&self) -> &'static str {
            "alias"
        }
        async fn search(
            &self,
            _q: &str,
            _lt: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(self.results.clone())
        }
        async fn fetch_details(&self, id: &str) -> Result<ProviderMetadata, ProviderError> {
            let title = self
                .results
                .iter()
                .find(|r| r.provider_id == id)
                .map(|r| r.title.clone())
                .unwrap_or_default();
            Ok(ProviderMetadata {
                provider_id: id.to_owned(),
                title,
                provider: "alias".into(),
                ..Default::default()
            })
        }
        async fn fetch_alternate_titles(
            &self,
            provider_id: &str,
            _lt: &LibraryType,
            _language: &str,
        ) -> Result<Vec<crate::types::ProviderAlternateTitle>, ProviderError> {
            Ok(self.aliases.get(provider_id).cloned().unwrap_or_default())
        }
    }

    fn result(id: &str, title: &str, year: Option<i64>) -> ProviderSearchResult {
        ProviderSearchResult {
            provider_id: id.into(),
            title: title.into(),
            year,
            media_type: ProviderMediaType::Tv,
            poster_url: None,
        }
    }

    #[tokio::test]
    async fn gateway_matches_by_alternate_title_lazily() {
        let mut aliases = HashMap::new();
        aliases.insert(
            "arabic".to_owned(),
            vec![crate::types::ProviderAlternateTitle {
                language: Some("ar".into()),
                title: "Game of Thrones".into(),
            }],
        );
        let provider = Arc::new(AliasProvider {
            results: vec![
                result("arabic", "صراع العروش", Some(2011)),
                result("other", "Other Show", Some(2011)),
            ],
            aliases,
        });
        let gateway = Gateway::new().with_match_providers(LibraryType::Tv, vec![provider]);
        let meta = gateway
            .resolve_with_language(
                &parsed("Game of Thrones", Some(2011)),
                &LibraryType::Tv,
                "ar",
            )
            .await
            .expect("alternate title must match");
        assert_eq!(meta.title, "صراع العروش");
        assert!(!meta.needs_review);
    }

    #[tokio::test]
    async fn gateway_flags_exact_title_with_small_year_delta_for_review() {
        let provider = Arc::new(AliasProvider {
            results: vec![result("movie-1", "Example Title", Some(2019))],
            aliases: HashMap::new(),
        });
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![provider]);
        let meta = gateway
            .resolve(&parsed("Example Title", Some(2020)), &LibraryType::Movie)
            .await
            .expect("exact title ±1 year matches");
        assert!(meta.needs_review, "year delta 1 must be flagged for review");
    }

    #[tokio::test]
    async fn gateway_rejects_exact_title_with_large_year_delta() {
        let provider = Arc::new(AliasProvider {
            results: vec![result("movie-1", "Example Title", Some(2015))],
            aliases: HashMap::new(),
        });
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![provider]);
        let result = gateway
            .resolve(&parsed("Example Title", Some(2020)), &LibraryType::Movie)
            .await;
        assert!(matches!(result, Err(GatewayError::Ambiguous)));
    }

    #[tokio::test]
    async fn gateway_matches_exact_romanized_alias_without_false_positive() {
        let mut aliases = HashMap::new();
        aliases.insert(
            "ara".to_owned(),
            vec![crate::types::ProviderAlternateTitle {
                language: Some("ar".into()),
                title: "كتاب".into(),
            }],
        );
        let provider = Arc::new(AliasProvider {
            results: vec![
                result("ara", "شيء آخر", None),
                result("unrelated", "Something Else", None),
            ],
            aliases,
        });
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![provider]);
        let meta = gateway
            .resolve(&parsed("ktab", None), &LibraryType::Movie)
            .await
            .expect("exact romanization must match");
        assert_eq!(meta.title, "شيء آخر");
    }

    struct LanguageRecordingProvider {
        fetched_languages: Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl MatchProvider for LanguageRecordingProvider {
        fn name(&self) -> &'static str {
            "language_recording"
        }
        async fn search(
            &self,
            _q: &str,
            _lt: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![result("lang-1", "Example Title", Some(2020))])
        }
        async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
            Err(ProviderError::ProviderFailure(
                "plain fetch_details must not be used when a language is resolved".into(),
            ))
        }
        async fn fetch_details_with_language(
            &self,
            id: &str,
            language: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            self.fetched_languages
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(language.to_owned());
            Ok(ProviderMetadata {
                provider_id: id.to_owned(),
                title: "Example Title".into(),
                provider: self.name().into(),
                ..Default::default()
            })
        }
    }

    #[tokio::test]
    async fn gateway_forwards_resolved_language_to_detail_fetch() {
        let fetched_languages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let provider = Arc::new(LanguageRecordingProvider {
            fetched_languages: Arc::clone(&fetched_languages),
        });
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![provider]);
        gateway
            .resolve_with_language(
                &parsed("Example Title", Some(2020)),
                &LibraryType::Movie,
                "ar",
            )
            .await
            .expect("match");
        assert_eq!(
            fetched_languages
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_slice(),
            ["ar"]
        );
    }

    struct RateLimitedAlternateProvider {
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl MatchProvider for RateLimitedAlternateProvider {
        fn name(&self) -> &'static str {
            "ratelimited_alias"
        }
        async fn search(
            &self,
            _q: &str,
            _lt: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![
                result("a", "One", Some(2020)),
                result("b", "Two", Some(2020)),
            ])
        }
        async fn fetch_details(&self, id: &str) -> Result<ProviderMetadata, ProviderError> {
            Ok(ProviderMetadata {
                provider_id: id.into(),
                title: "One".into(),
                provider: "ratelimited_alias".into(),
                ..Default::default()
            })
        }
        async fn fetch_alternate_titles(
            &self,
            _profile_id: &str,
            _lt: &LibraryType,
            _language: &str,
        ) -> Result<Vec<crate::types::ProviderAlternateTitle>, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(ProviderError::RateLimited("slow down".into()))
        }
    }

    #[tokio::test]
    async fn alternate_title_rate_limit_cools_down_and_stops_fanout() {
        let provider = Arc::new(RateLimitedAlternateProvider {
            calls: AtomicUsize::new(0),
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![provider.clone()]);
        let result = gateway
            .resolve(&parsed("Example Title", Some(2020)), &LibraryType::Movie)
            .await;
        assert!(matches!(result, Err(GatewayError::Ambiguous)));
        assert_eq!(
            provider.calls.load(Ordering::SeqCst),
            1,
            "one rate limit must stop the per-candidate fan-out and cool the provider"
        );
        assert!(gateway.is_cooling_down("ratelimited_alias"));
    }
}
