//! Provider gateway — resolves metadata by walking the configured pipeline.
//!
//! The [`Gateway`] replaces the hardcoded provider precedence in
//! `EnrichmentService::search_and_fetch` with a configurable, per-library-type
//! ordered pipeline of match providers and field enrichers.
//!
//! # Pipeline
//!
//! 1. Walk match providers in order with a single year-less query (the parsed
//!    year is applied client-side during candidate selection, never appended
//!    to the query). Fall through on `NotFound`/empty results only. Abort on
//!    `ProviderFailure`, `RateLimited`, `InvalidCredentials`.
//! 2. Unique candidates win by exact-title / year disambiguation; ambiguous
//!    candidate lists are unioned across providers and matched by consensus
//!    (a candidate returned by more than one distinct provider). Never
//!    auto-pick a maybe-wrong match (A1).
//! 3. If a match is found, run all field enrichers on the result.
//! 4. Field enrichers are best-effort — a failure logs and continues.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::error::{GatewayError, ProviderError};
use crate::pacing::RateLimiter;
use crate::traits::{FieldEnricher, MatchProvider, RateLimit};
use crate::types::{
    ProviderCandidate, ProviderMediaType, ProviderMetadata, ProviderSearchHit, ProviderSearchResult,
};
use mariner_types::LibraryType;
use mariner_types::ParsedFilename;

/// Cap on the user-facing provider meta-search. The request dialog shows a
/// shortlist, not the whole provider catalog.
pub const MAX_SEARCH_CANDIDATES: usize = 20;

/// Whether a provider hit belongs to the media type the user asked for.
/// `Other` results (music, podcasts, …) are never requestable in v1.
fn media_type_matches(result: &ProviderMediaType, wanted: &LibraryType) -> bool {
    matches!(
        (result, wanted),
        (ProviderMediaType::Movie, LibraryType::Movie) | (ProviderMediaType::Tv, LibraryType::Tv)
    )
}

/// A missing year is compatible with anything; two present years within one
/// year are treated as the same release (providers disagree on the exact
/// release/first-air date). Larger gaps are different titles.
fn years_compatible(a: Option<i64>, b: Option<i64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() <= 1,
        _ => true,
    }
}

/// Show-equality for titles: exact after normalization, or equal once the
/// leading article is dropped ("The Matrix" / "Matrix").
fn titles_similar(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    strip_leading_article(a) == strip_leading_article(b)
}

fn strip_leading_article(title: &str) -> &str {
    title
        .strip_prefix("the ")
        .or_else(|| title.strip_prefix("a "))
        .or_else(|| title.strip_prefix("an "))
        .unwrap_or(title)
}

/// Whether an incoming provider hit is the same title as an existing
/// candidate. Providers localize titles differently — TMDb returns the
/// English title plus the original-language one as an alias, TVDb may return
/// only the localized title — so any normalized title or alias overlap counts
/// as the same work.
fn titles_overlap(candidate: &ProviderCandidate, title: &str, aliases: &[String]) -> bool {
    let existing: Vec<String> = std::iter::once(candidate.title.as_str())
        .chain(candidate.title_aliases.iter().map(String::as_str))
        .map(normalize_title)
        .filter(|value| !value.is_empty())
        .collect();
    if existing.is_empty() {
        return false;
    }
    std::iter::once(title)
        .chain(aliases.iter().map(String::as_str))
        .map(normalize_title)
        .filter(|value| !value.is_empty())
        .any(|incoming| {
            existing
                .iter()
                .any(|known| titles_similar(known, &incoming))
        })
}

/// Merge one title into a candidate's alias set without duplicates.
fn push_alias(aliases: &mut Vec<String>, title: &str) {
    let normalized = normalize_title(title);
    if normalized.is_empty() {
        return;
    }
    let already_known = aliases
        .iter()
        .any(|existing| titles_similar(&normalize_title(existing), &normalized));
    if !already_known {
        aliases.push(title.to_owned());
    }
}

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
    /// A successful resolve is always a **confident** match — returned only
    /// when a candidate is uniquely selectable (single result, unique exact
    /// title, unique year within the exact-title set, or unique year across
    /// all candidates) or when multiple independent providers agree on the
    /// same candidate (cross-provider consensus). There is no `needs_review`
    /// on success: ambiguous selections never auto-pick (A1) — they surface
    /// as [`GatewayError::Ambiguous`] so the enrichment layer flags the item
    /// for the admin's manual resolve.
    pub async fn resolve(
        &self,
        parsed: &ParsedFilename,
        library_type: &LibraryType,
    ) -> Result<ProviderMetadata, GatewayError> {
        // Step 1: Walk match providers
        let match_providers = self
            .match_providers
            .get(library_type)
            .ok_or(GatewayError::NoMatchProvider(*library_type))?;

        // Single year-less query. Appending the parsed year ("The Matrix
        // 1999") pushes many titles past TMDb's relevance cutoff (0 results),
        // and franchise titles return multiple same-year candidates that
        // abort as ambiguous before a no-year retry could run. The year is
        // applied client-side during candidate selection instead — it is
        // never appended to the search query.
        let query = parsed.title.clone();

        let mut metadata = self
            .walk_match_providers(match_providers, parsed, library_type, &query)
            .await?
            .ok_or_else(|| {
                let log_query = mariner_types::truncate_chars(&query, 200);
                tracing::info!(
                    query = %log_query,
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

        Ok(metadata)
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

    /// Best-effort meta-search across every configured match provider for one
    /// library type — the request dialog's provider search.
    ///
    /// Unlike [`Gateway::resolve`], this never picks a match: it returns a
    /// shortlist for a human. A single provider failing must not hide results
    /// from another, so failures are logged and skipped; only a completely
    /// failed search surfaces the last error. Empty results from all providers
    /// are `Ok(vec![])` (the UI renders "no matches").
    ///
    /// Results are filtered to the requested media type, merged across
    /// providers when the normalized title and release year are compatible
    /// (the same title often appears once per provider, sometimes with a
    /// missing or one-year-off date), and capped at
    /// [`MAX_SEARCH_CANDIDATES`]. The first provider in config order wins the
    /// identity; later hits only fill missing year/overview/poster fields.
    pub async fn search_candidates(
        &self,
        query: &str,
        library_type: &LibraryType,
    ) -> Result<Vec<ProviderCandidate>, GatewayError> {
        let providers = self
            .match_providers
            .get(library_type)
            .ok_or(GatewayError::NoMatchProvider(*library_type))?;

        let mut candidates: Vec<ProviderCandidate> = Vec::new();
        let mut last_error: Option<ProviderError> = None;

        for provider in providers {
            self.pace(provider.name()).await;
            match provider.search_with_details(query, library_type).await {
                Ok(hits) => {
                    for hit in hits {
                        let ProviderSearchHit {
                            result,
                            overview,
                            poster_url,
                            alternate_titles,
                        } = hit;
                        if !media_type_matches(&result.media_type, library_type) {
                            continue;
                        }
                        let normalized = normalize_title(&result.title);
                        if normalized.is_empty() {
                            continue;
                        }
                        if let Some(existing) = candidates.iter_mut().find(|candidate| {
                            years_compatible(candidate.year, result.year)
                                && titles_overlap(candidate, &result.title, &alternate_titles)
                        }) {
                            if existing.year.is_none() {
                                existing.year = result.year;
                            }
                            if existing.overview.is_none() {
                                existing.overview = overview;
                            }
                            if existing.poster_url.is_none() {
                                existing.poster_url = poster_url;
                            }
                            push_alias(&mut existing.title_aliases, &result.title);
                            for alias in alternate_titles {
                                push_alias(&mut existing.title_aliases, &alias);
                            }
                            continue;
                        }
                        candidates.push(ProviderCandidate {
                            provider: provider.name().to_owned(),
                            provider_id: result.provider_id,
                            title: result.title,
                            year: result.year,
                            media_type: result.media_type,
                            overview,
                            poster_url,
                            title_aliases: alternate_titles,
                        });
                        if candidates.len() >= MAX_SEARCH_CANDIDATES {
                            return Ok(candidates);
                        }
                    }
                }
                Err(ProviderError::NotFound(_)) => {
                    // No hits from this provider is a normal empty arm.
                }
                Err(e) => {
                    tracing::warn!(
                        provider = provider.name(),
                        query_len = query.chars().count(),
                        error = %e,
                        "provider search failed — continuing with other providers"
                    );
                    last_error = Some(e);
                }
            }
        }

        if candidates.is_empty() {
            if let Some(error) = last_error {
                return Err(GatewayError::Aborted(error));
            }
        }
        Ok(candidates)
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

    /// Fetch the lightweight display summary for a provider id through one
    /// named provider. Used when submitting a request so a slow full-detail
    /// fetch (credits/people fan-out) never blocks the HTTP create.
    pub async fn fetch_provider_summary(
        &self,
        name: &str,
        provider_id: &str,
        library_type: &LibraryType,
    ) -> Result<ProviderMetadata, GatewayError> {
        let provider = self.find_match_provider(name, library_type)?;
        self.pace(provider.name()).await;
        let canonical_id = provider.canonical_provider_id(provider_id, library_type);
        Ok(provider.fetch_summary(&canonical_id).await?)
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
    /// first confident match. Returns `None` when every provider falls
    /// through (NotFound/empty only) and aborts on `ProviderFailure`,
    /// `RateLimited`, or `InvalidCredentials` — same semantics as the outer
    /// fall-through.
    ///
    /// When no provider yields a unique match, the candidates each provider
    /// rejected as ambiguous are unioned and checked for cross-provider
    /// consensus: a candidate returned by more than one DISTINCT provider is
    /// trusted (two independent catalogs agreeing on the same entry), and
    /// details are fetched from the first provider that contributed it.
    async fn walk_match_providers(
        &self,
        match_providers: &[Arc<dyn MatchProvider>],
        parsed: &ParsedFilename,
        library_type: &LibraryType,
        query: &str,
    ) -> Result<Option<ProviderMetadata>, GatewayError> {
        // Candidates `select_best` rejected as ambiguous, kept per provider
        // (deduped by provider_id) for the cross-provider consensus pass.
        let mut ambiguous: Vec<(Arc<dyn MatchProvider>, Vec<ProviderSearchResult>)> = Vec::new();

        for mp in match_providers {
            self.pace(mp.name()).await;

            // Pre-alpha: log the exact query at info so operator logs show
            // what was sent to each provider without running at debug level.
            // The field is truncated so a hostile/typo'd query can't balloon
            // the log line (M14). `yearless` flags that the query is the bare
            // title by design — the parsed year is applied client-side.
            let log_query = mariner_types::truncate_chars(query, 200);
            tracing::info!(
                query = %log_query,
                provider = mp.name(),
                media_type = ?library_type,
                yearless = true,
                "metadata provider search"
            );

            let results = mp.search(query, library_type).await;

            match results {
                Ok(results) if !results.is_empty() => match select_best(results.clone(), parsed) {
                    Ok(selection) => {
                        self.pace(mp.name()).await;
                        let meta = mp.fetch_details(&selection.provider_id).await?;
                        return Ok(Some(meta));
                    }
                    // Ambiguous (multiple equally-plausible candidates) — do
                    // NOT auto-pick (A1). Keep the candidates for the
                    // consensus pass: the next provider may agree on one of
                    // them, or may return a cleaner unique match.
                    Err(ProviderError::AmbiguousMatch(_)) => {
                        ambiguous.push((mp.clone(), dedupe_by_provider_id(results)));
                    }
                    Err(e) => return Err(GatewayError::from(e)),
                },
                Ok(_) | Err(ProviderError::NotFound(_)) => continue,
                Err(e) => return Err(GatewayError::from(e)),
            }
        }

        // No provider produced a confident match — look for cross-provider
        // agreement among the ambiguous candidates. The agreed algorithm:
        // group by (normalized title, year) first (same title AND same year
        // across providers is the strongest agreement signal); when that pass
        // yields anything other than exactly one consensus candidate — zero
        // agreement OR several groups spanning multiple providers — retry
        // ignoring the year (providers disagree on dates more than on titles;
        // two same-title different-year entries collapse into one title
        // group, which the year pass would have split into several).
        if !ambiguous.is_empty() {
            match consensus_match(&ambiguous, true) {
                ConsensusOutcome::Match(contributors) => {
                    let meta = self.fetch_consensus_details(contributors).await?;
                    return Ok(Some(meta));
                }
                ConsensusOutcome::Multiple | ConsensusOutcome::None => {
                    // No unique (title, year) consensus — retry title-only.
                    match consensus_match(&ambiguous, false) {
                        ConsensusOutcome::Match(contributors) => {
                            let meta = self.fetch_consensus_details(contributors).await?;
                            return Ok(Some(meta));
                        }
                        ConsensusOutcome::Multiple | ConsensusOutcome::None => {
                            return Err(GatewayError::Ambiguous)
                        }
                    }
                }
            }
        }

        Ok(None)
    }

    /// Fetch details for a consensus-matched candidate, trying each provider
    /// that contributed it. Provider-scoped ids are not interchangeable — each
    /// contributor is called with the candidate id IT returned — so a
    /// transient failure from the first contributor doesn't lose the match:
    /// the next agreeing provider is tried before aborting.
    async fn fetch_consensus_details(
        &self,
        contributors: Vec<(Arc<dyn MatchProvider>, String)>,
    ) -> Result<ProviderMetadata, GatewayError> {
        let mut last_err: Option<GatewayError> = None;
        for (provider, provider_id) in contributors {
            self.pace(provider.name()).await;
            match provider.fetch_details(&provider_id).await {
                Ok(meta) => return Ok(meta),
                Err(e) => last_err = Some(GatewayError::from(e)),
            }
        }
        Err(last_err.unwrap_or(GatewayError::Ambiguous))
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
/// Selection ladder (first step that yields exactly one candidate wins):
/// 1. Dedupe by `provider_id` (searches can return the same entry twice).
/// 2. Zero results → [`ProviderError::NotFound`]; exactly one → pick.
/// 3. With a parsed year: unique year match across ALL results.
/// 4. Unique exact-title match (normalized title equals the parsed title).
/// 5. Otherwise ambiguous — never auto-pick (A1).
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
        return Ok(SearchSelection {
            provider_id: results[0].provider_id.clone(),
        });
    }

    let parsed_title = normalize_title(&parsed.title);

    // With a parsed year, a unique year match across ALL results is tried
    // first — TVDb names US editions "The Office (US)" / "House of Cards
    // (US)" / "Genius (2017)" while the UK originals hold the bare title,
    // so an exact-title set can contain only the wrong edition while the
    // parsed year uniquely identifies the right entry (Issue 9).
    if let Some(parsed_year) = parsed.year {
        let year_matches: Vec<&ProviderSearchResult> = results
            .iter()
            .filter(|r| r.year == Some(parsed_year))
            .collect();
        if year_matches.len() == 1 {
            return Ok(SearchSelection {
                provider_id: year_matches[0].provider_id.clone(),
            });
        }
    }

    // Exact-title set: candidates whose normalized title equals the parsed
    // title. Exactly one → pick; several → ambiguous (fall through).
    let exact: Vec<&ProviderSearchResult> = results
        .iter()
        .filter(|r| normalize_title(&r.title) == parsed_title)
        .collect();

    if exact.len() == 1 {
        return Ok(SearchSelection {
            provider_id: exact[0].provider_id.clone(),
        });
    }

    // Multiple results, couldn't disambiguate — do NOT auto-pick (never
    // present a maybe-wrong match as correct). The caller surfaces this as
    // `GatewayError::Ambiguous` (or feeds the consensus pass) and stores
    // nothing; the admin resolves it.
    Err(ProviderError::AmbiguousMatch(format!(
        "{} candidates for '{}', none uniquely selectable",
        results.len(),
        parsed.title
    )))
}

/// Normalize a title for comparison: lowercase, non-alphanumeric → space,
/// collapse whitespace, trim ("The.Matrix: Reloaded" → "the matrix
/// reloaded"). Shared by the cross-provider consensus pass and the health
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

/// Remove duplicate results sharing a `provider_id`, keeping the first
/// occurrence (search endpoints can return the same entry twice).
fn dedupe_by_provider_id(results: Vec<ProviderSearchResult>) -> Vec<ProviderSearchResult> {
    let mut seen = HashSet::new();
    results
        .into_iter()
        .filter(|r| seen.insert(r.provider_id.clone()))
        .collect()
}

// ── Cross-provider consensus ────────────────────────────────────────────────

/// Outcome of the cross-provider consensus pass.
enum ConsensusOutcome {
    /// Exactly one candidate group spanned more than one distinct provider —
    /// carries every contributing (provider, candidate-id) pair so details
    /// can be fetched from each contributor's OWN candidate id (provider ids
    /// are not interchangeable).
    Match(Vec<(Arc<dyn MatchProvider>, String)>),
    /// No group spanned more than one provider.
    None,
    /// More than one group spanned more than one provider.
    Multiple,
}

/// A group of candidates sharing a `(normalized title, year)` key, tracking
/// which distinct providers contributed.
struct ConsensusGroup {
    /// The contributing `(provider, provider_id)` pairs in walk order — the
    /// first pair is the details-fetch default; the rest are fallbacks.
    contributors: Vec<(Arc<dyn MatchProvider>, String)>,
}

/// Look for cross-provider agreement among the candidate lists each provider
/// rejected as ambiguous. With `include_year`, candidates are grouped by
/// `(normalized_title, year)` — `None` matches `None`; without it, grouping
/// is by `normalized_title` alone. A group is a consensus candidate when
/// candidates from more than one DISTINCT provider landed in it.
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

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{NotFoundProvider, StubProvider};
    use crate::types::ProviderMediaType;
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
        let meta = gateway
            .resolve(&parsed("Inception", Some(2010)), &LibraryType::Movie)
            .await
            .unwrap();
        assert_eq!(meta.title, "Inception");
    }

    #[tokio::test]
    async fn gateway_respects_provider_order() {
        let gateway = Gateway::new()
            .with_match_providers(LibraryType::Movie, vec![stub_not_found(), stub_match()]);
        let result = gateway
            .resolve(&parsed("Inception", Some(2010)), &LibraryType::Movie)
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

    // ── Single-query semantics ────────────────────────────────────────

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
                title: "Inception".into(),
                year: Some(2010),
                media_type: ProviderMediaType::Movie,
            }])
        }
        async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
            Ok(ProviderMetadata {
                provider_id: "counting-1".into(),
                title: "Inception".into(),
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
        // Issue 1: the parsed year is NEVER appended to the search query —
        // "Can't Complain 2007" 404s on TMDb (relevance cutoff) while
        // "Can't Complain" matches, and franchise titles return multiple
        // same-year candidates that abort before any retry could run. The
        // provider must see exactly one call, with the bare title; the year
        // is applied client-side during selection instead.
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
                    title: "Can't Complain".into(),
                    year: Some(2007),
                    media_type: ProviderMediaType::Movie,
                }])
            }
            async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
                Ok(ProviderMetadata {
                    provider_id: "year_sensitive-1".into(),
                    title: "Can't Complain".into(),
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
            .resolve(&parsed("Can't Complain", Some(2007)), &LibraryType::Movie)
            .await
            .expect("yearless query should match");
        assert_eq!(meta.title, "Can't Complain");
        let queries = provider.queries.lock().unwrap();
        assert_eq!(
            queries.len(),
            1,
            "exactly one query — no year query, no yearless retry"
        );
        assert_eq!(
            queries[0], "Can't Complain",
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
            .resolve(&parsed("Inception", None), &LibraryType::Movie)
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
            .resolve(&parsed("Inception", Some(2010)), &LibraryType::Movie)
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
            .resolve(&parsed("Inception", Some(2010)), &LibraryType::Movie)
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
            .resolve(&parsed("Inception", Some(2010)), &LibraryType::Movie)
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

        let meta = gateway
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
            provider_id: "stub-movie-inception".into(),
            title: "Inception".into(),
            year: Some(2010),
            media_type: ProviderMediaType::Movie,
        }];
        let parsed = parsed("Inception", Some(2010));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "stub-movie-inception");
    }

    #[tokio::test]
    async fn select_best_year_disambiguation_picks_correct_year() {
        // Step 4: several exact-title candidates, exactly one carries the
        // parsed year → the year match within the exact-title set wins
        // (franchise remakes share the title; the year picks the right
        // entry).
        let results = vec![
            ProviderSearchResult {
                provider_id: "original".into(),
                title: "Movie".into(),
                year: Some(1999),
                media_type: ProviderMediaType::Movie,
            },
            ProviderSearchResult {
                provider_id: "remake".into(),
                title: "Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
            },
            ProviderSearchResult {
                provider_id: "reboot".into(),
                title: "Movie".into(),
                year: Some(2021),
                media_type: ProviderMediaType::Movie,
            },
        ];
        let parsed = parsed("Movie", Some(1999));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "original");
    }

    #[tokio::test]
    async fn select_best_year_across_all_picks_when_no_exact_title() {
        // Step 5: no exact-title match (the parsed title is a fragment the
        // provider expands), but exactly one candidate carries the parsed
        // year → picked across ALL results.
        let results = vec![
            ProviderSearchResult {
                provider_id: "reloaded".into(),
                title: "The Matrix Reloaded".into(),
                year: Some(2003),
                media_type: ProviderMediaType::Movie,
            },
            ProviderSearchResult {
                provider_id: "matrix".into(),
                title: "The Matrix".into(),
                year: Some(1999),
                media_type: ProviderMediaType::Movie,
            },
            ProviderSearchResult {
                provider_id: "revolutions".into(),
                title: "The Matrix Revolutions".into(),
                year: Some(2003),
                media_type: ProviderMediaType::Movie,
            },
        ];
        let parsed = parsed("Matrix", Some(1999));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "matrix");
    }

    #[tokio::test]
    async fn select_best_year_across_all_beats_unique_exact_title() {
        // Issue 9 regression: TVDb names US editions "The Office (US)" while
        // the UK original holds the bare title, so the exact-title set can
        // contain only the WRONG edition. The unique year match across ALL
        // results must be tried first — picking the exact-title entry at the
        // wrong year would match a 2005 file to the 2001 UK original.
        let results = vec![
            ProviderSearchResult {
                provider_id: "uk-original".into(),
                title: "The Office".into(),
                year: Some(2001),
                media_type: ProviderMediaType::Movie,
            },
            ProviderSearchResult {
                provider_id: "us-edition".into(),
                title: "The Office (US)".into(),
                year: Some(2005),
                media_type: ProviderMediaType::Movie,
            },
        ];
        let parsed = parsed("The Office", Some(2005));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "us-edition");
    }

    #[tokio::test]
    async fn select_best_exact_title_unique_picks_despite_non_exact_candidates() {
        // Step 3: exactly one exact-title match wins even when the provider
        // also returned sequels/prequels with different titles.
        let results = vec![
            ProviderSearchResult {
                provider_id: "sequel".into(),
                title: "Movie 2".into(),
                year: Some(2023),
                media_type: ProviderMediaType::Movie,
            },
            ProviderSearchResult {
                provider_id: "prequel".into(),
                title: "Movie 0".into(),
                year: Some(2001),
                media_type: ProviderMediaType::Movie,
            },
            ProviderSearchResult {
                provider_id: "exact".into(),
                title: "Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
            },
        ];
        let parsed = parsed("Movie", Some(2020));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "exact");
    }

    #[tokio::test]
    async fn select_best_dedupes_results_by_provider_id() {
        // Search endpoints can return the same entry twice — duplicate
        // provider_ids are collapsed into one candidate before selection.
        let results = vec![
            ProviderSearchResult {
                provider_id: "dup".into(),
                title: "Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
            },
            ProviderSearchResult {
                provider_id: "dup".into(),
                title: "Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
            },
        ];
        let parsed = parsed("Movie", Some(2020));
        let sel = select_best(results, &parsed).unwrap();
        assert_eq!(sel.provider_id, "dup");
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

    // ── Cross-provider consensus ─────────────────────────────────────────

    /// Returns ambiguous candidates for any query (two same-title entries)
    /// and records which ids were fetched via `fetch_details`.
    struct AmbiguousProvider {
        name: &'static str,
        fetched_ids: Mutex<Vec<String>>,
        /// `(provider_id, title, year)` triples returned by `search`.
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
        // Two providers both return ambiguous candidate lists; exactly one
        // candidate ("Shared Title") appears in BOTH → cross-provider
        // consensus matches it, fetching details from the FIRST provider
        // that contributed it.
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

    /// Same shape as [`AmbiguousProvider`] but fails `fetch_details` for ids
    /// listed in `fail_on` — exercises the consensus details-fallback.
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
        // Both providers are ambiguous (two same-title candidates each) and
        // agree on "Shared Title". The FIRST contributor's fetch_details
        // fails transiently — the resolve must not abort: the second agreeing
        // provider is tried with ITS OWN candidate id.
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
        // The year pass can split ONE title into several (title, year) groups
        // when both providers carry the same title at different years (e.g.
        // "Ghostbusters" 1984 + 2016 in both catalogs, TV-style with no
        // parsed year). That yields Multiple consensus groups — the agreed
        // algorithm falls back to title-only grouping, which collapses them
        // into one title seen in both providers → matched.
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
        // under (title, year) OR title alone → Ambiguous (never auto-pick).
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
        // A single ambiguous provider has no cross-provider agreement to
        // find — the resolve stays ambiguous (A1).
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
                title: "Inception".into(),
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

    /// A provider whose search payload carries localized title aliases — the
    /// shape TMDb returns (`title` + `original_title`).
    struct AliasProvider {
        name: &'static str,
        title: &'static str,
        aliases: &'static [&'static str],
    }

    #[async_trait::async_trait]
    impl MatchProvider for AliasProvider {
        fn name(&self) -> &'static str {
            self.name
        }

        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![result(
                "alias-1",
                self.title,
                2024,
                ProviderMediaType::Movie,
            )])
        }

        async fn search_with_details(
            &self,
            query: &str,
            media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchHit>, ProviderError> {
            Ok(self
                .search(query, media_type)
                .await?
                .into_iter()
                .map(|result| ProviderSearchHit {
                    result,
                    overview: None,
                    poster_url: None,
                    alternate_titles: self
                        .aliases
                        .iter()
                        .map(|alias| (*alias).to_owned())
                        .collect(),
                })
                .collect())
        }

        async fn fetch_details(
            &self,
            provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Err(ProviderError::NotFound(provider_id.to_owned()))
        }
    }

    struct CandidateProvider {
        name: &'static str,
        results: Vec<ProviderSearchResult>,
        failure: bool,
    }

    #[async_trait::async_trait]
    impl MatchProvider for CandidateProvider {
        fn name(&self) -> &'static str {
            self.name
        }

        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            if self.failure {
                Err(ProviderError::ProviderFailure(format!(
                    "{} is down",
                    self.name
                )))
            } else {
                Ok(self.results.clone())
            }
        }

        async fn fetch_details(
            &self,
            provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Err(ProviderError::NotFound(provider_id.to_owned()))
        }
    }

    fn result(
        provider_id: &str,
        title: &str,
        year: i64,
        media_type: ProviderMediaType,
    ) -> ProviderSearchResult {
        ProviderSearchResult {
            provider_id: provider_id.into(),
            title: title.into(),
            year: Some(year),
            media_type,
        }
    }

    #[tokio::test]
    async fn search_candidates_aggregates_filters_and_dedupes() {
        let alpha = Arc::new(CandidateProvider {
            name: "alpha",
            results: vec![
                result("alpha-movie-1", "Inception", 2010, ProviderMediaType::Movie),
                result("alpha-music-1", "Song", 2010, ProviderMediaType::Music),
            ],
            failure: false,
        });
        let beta = Arc::new(CandidateProvider {
            name: "beta",
            results: vec![
                result("beta-movie-9", "Inception", 2010, ProviderMediaType::Movie),
                result("beta-movie-2", "Beta", 2020, ProviderMediaType::Movie),
            ],
            failure: false,
        });
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![alpha, beta]);

        let candidates = gateway
            .search_candidates("inception", &LibraryType::Movie)
            .await
            .expect("search");
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].provider, "alpha");
        assert_eq!(candidates[0].provider_id, "alpha-movie-1");
        assert_eq!(candidates[1].title, "Beta");
    }

    #[tokio::test]
    async fn search_candidates_caps_the_shortlist() {
        let results = (0..30)
            .map(|index| {
                result(
                    &format!("alpha-{index}"),
                    &format!("Title {index}"),
                    2020,
                    ProviderMediaType::Movie,
                )
            })
            .collect();
        let alpha = Arc::new(CandidateProvider {
            name: "alpha",
            results,
            failure: false,
        });
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![alpha]);
        let candidates = gateway
            .search_candidates("title", &LibraryType::Movie)
            .await
            .expect("search");
        assert_eq!(candidates.len(), MAX_SEARCH_CANDIDATES);
    }

    #[tokio::test]
    async fn search_candidates_merges_same_title_with_compatible_years() {
        let alpha = Arc::new(CandidateProvider {
            name: "alpha",
            results: vec![result(
                "alpha-1",
                "Boushkash",
                2024,
                ProviderMediaType::Movie,
            )],
            failure: false,
        });
        let beta = Arc::new(CandidateProvider {
            name: "beta",
            results: vec![result(
                "beta-1",
                "Boushkash!",
                2025,
                ProviderMediaType::Movie,
            )],
            failure: false,
        });
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![alpha, beta]);
        let candidates = gateway
            .search_candidates("boushkash", &LibraryType::Movie)
            .await
            .expect("search");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].provider, "alpha");
        assert_eq!(candidates[0].provider_id, "alpha-1");
    }

    #[tokio::test]
    async fn search_candidates_merges_localized_titles_through_aliases() {
        let english = Arc::new(AliasProvider {
            name: "tmdb",
            title: "Can't Complain",
            aliases: &["\u{0645}\u{0627}\u{0641}\u{064a}\u{0634} \u{062d}\u{0627}\u{062c}\u{0629} \u{062a}\u{0636}\u{062d}\u{0643}"],
        });
        let arabic = Arc::new(AliasProvider {
            name: "tvdb",
            title: "\u{0645}\u{0627}\u{0641}\u{064a}\u{0634} \u{062d}\u{0627}\u{062c}\u{0629} \u{062a}\u{0636}\u{062d}\u{0643}",
            aliases: &[],
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![english, arabic]);
        let candidates = gateway
            .search_candidates("can't complain", &LibraryType::Movie)
            .await
            .expect("search");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].title, "Can't Complain");
        assert_eq!(candidates[0].provider, "tmdb");
    }

    #[tokio::test]
    async fn search_candidates_keeps_same_title_with_distant_years() {
        let alpha = Arc::new(CandidateProvider {
            name: "alpha",
            results: vec![result("alpha-1", "Dune", 1984, ProviderMediaType::Movie)],
            failure: false,
        });
        let beta = Arc::new(CandidateProvider {
            name: "beta",
            results: vec![result("beta-1", "Dune", 2021, ProviderMediaType::Movie)],
            failure: false,
        });
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![alpha, beta]);
        let candidates = gateway
            .search_candidates("dune", &LibraryType::Movie)
            .await
            .expect("search");
        assert_eq!(candidates.len(), 2);
    }

    #[tokio::test]
    async fn search_candidates_returns_empty_when_all_providers_have_no_hits() {
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![stub_not_found()]);
        let candidates = gateway
            .search_candidates("nothing", &LibraryType::Movie)
            .await
            .expect("empty is not an error");
        assert!(candidates.is_empty());
    }

    #[tokio::test]
    async fn search_candidates_continues_after_one_provider_fails() {
        let broken = Arc::new(CandidateProvider {
            name: "broken",
            results: Vec::new(),
            failure: true,
        });
        let working = Arc::new(CandidateProvider {
            name: "working",
            results: vec![result("working-1", "Found", 2024, ProviderMediaType::Movie)],
            failure: false,
        });
        let gateway =
            Gateway::new().with_match_providers(LibraryType::Movie, vec![broken, working]);
        let candidates = gateway
            .search_candidates("found", &LibraryType::Movie)
            .await
            .expect("partial search");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].provider, "working");
    }

    #[tokio::test]
    async fn search_candidates_errors_when_all_providers_fail() {
        let first = Arc::new(CandidateProvider {
            name: "first",
            results: Vec::new(),
            failure: true,
        });
        let second = Arc::new(CandidateProvider {
            name: "second",
            results: Vec::new(),
            failure: true,
        });
        let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![first, second]);
        let err = gateway
            .search_candidates("found", &LibraryType::Movie)
            .await
            .expect_err("all failed");
        assert!(matches!(
            err,
            GatewayError::Aborted(ProviderError::ProviderFailure(_))
        ));
    }

    #[tokio::test]
    async fn search_candidates_requires_a_configured_provider() {
        let gateway = Gateway::new();
        let err = gateway
            .search_candidates("found", &LibraryType::Movie)
            .await
            .expect_err("no provider");
        assert!(matches!(
            err,
            GatewayError::NoMatchProvider(LibraryType::Movie)
        ));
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
