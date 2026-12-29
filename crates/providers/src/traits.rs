//! Provider traits: [`MatchProvider`], [`FieldEnricher`], [`ArtworkFetcher`].
//! The gateway dispatches each operation to the matching trait method.

use async_trait::async_trait;
use std::time::Duration;

use crate::error::ProviderError;
use crate::types::{ArtworkResult, ProviderMetadata, ProviderSearchResult};
use mariner_types::LibraryType;

/// Per-provider rate limit configuration.
#[derive(Debug, Clone)]
pub struct RateLimit {
    pub requests: u64,
    pub window: Duration,
    /// Human-readable source of this limit (e.g. "TMDb API docs").
    pub source: &'static str,
}

/// A provider that can search for and fetch metadata for media items.
#[async_trait]
pub trait MatchProvider: Send + Sync {
    /// Human-readable name of this provider (e.g. "TMDb", "MusicBrainz").
    fn name(&self) -> &'static str;

    async fn search(
        &self,
        query: &str,
        library_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError>;

    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError>;

    /// Search using an explicit per-call content language context (resolved from
    /// the library's language or the server fallback). Defaults to the
    /// provider's language-agnostic search for simple/stub providers.
    async fn search_with_language(
        &self,
        query: &str,
        library_type: &LibraryType,
        _language: &str,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        self.search(query, library_type).await
    }

    /// Search using an explicit per-call language and parsed-year context.
    /// Providers that support a separate year filter use it to avoid matching a
    /// different title from another year; default delegates to language-only.
    async fn search_with_filters(
        &self,
        query: &str,
        library_type: &LibraryType,
        language: &str,
        _year: Option<i64>,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        self.search_with_language(query, library_type, language)
            .await
    }

    /// Fetch details with an explicit per-call language context. Providers that
    /// harvest all supported translations still use this for request defaults.
    async fn fetch_details_with_language(
        &self,
        provider_id: &str,
        _language: &str,
    ) -> Result<ProviderMetadata, ProviderError> {
        self.fetch_details(provider_id).await
    }

    /// Fetch a replacement snapshot. Providers with lenient subtree fan-out
    /// must surface incomplete inventories as errors here.
    async fn fetch_replacement(
        &self,
        provider_id: &str,
        language: &str,
    ) -> Result<ProviderMetadata, ProviderError> {
        self.fetch_details_with_language(provider_id, language)
            .await
    }

    /// Fetch alternate/translated titles for one candidate, used lazily by the
    /// gateway only when primary-title matching fails or is ambiguous.
    async fn fetch_alternate_titles(
        &self,
        _provider_id: &str,
        _library_type: &LibraryType,
        _language: &str,
    ) -> Result<Vec<crate::types::ProviderAlternateTitle>, ProviderError> {
        Ok(Vec::new())
    }

    /// Return `id` in canonical scoped form for this provider — e.g. TMDB
    /// returns `tmdb-movie-<id>` for a movie library. An id already carrying
    /// this provider's prefix is returned unchanged, since a scoped id is
    /// unambiguous regardless of library type.
    fn canonical_provider_id(&self, id: &str, _library_type: &LibraryType) -> String {
        id.to_owned()
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        None
    }

    /// Whether this provider paces every HTTP request it makes through the
    /// shared pacer. The gateway skips its own pacing when true so a request is
    /// never double-paced.
    fn self_paced(&self) -> bool {
        false
    }
}

/// A provider that can enrich existing metadata with additional fields.
#[async_trait]
pub trait FieldEnricher: Send + Sync {
    /// Human-readable name of this provider (e.g. "Wikipedia").
    fn name(&self) -> &'static str;

    /// Whether this enricher has work to do for the given metadata. The
    /// gateway skips pacing *and* calling when this is `false`: a rate-limited
    /// enricher must not tax items it would skip anyway, or its pace would
    /// serialize the whole enrichment pipeline. Must mirror the conditions
    /// under which [`enrich`](Self::enrich) does real work.
    fn needs_enrichment(&self, _metadata: &ProviderMetadata, _library_type: &LibraryType) -> bool {
        true
    }

    async fn enrich(
        &self,
        metadata: &mut ProviderMetadata,
        library_type: &LibraryType,
    ) -> Result<(), ProviderError>;

    fn rate_limit(&self) -> Option<RateLimit> {
        None
    }
}

/// A provider that can fetch artwork for a matched item.
#[async_trait]
pub trait ArtworkFetcher: Send + Sync {
    /// Human-readable name of this provider (e.g. "Fanart.tv").
    fn name(&self) -> &'static str;

    async fn fetch_artwork(&self, provider_id: &str) -> Result<Vec<ArtworkResult>, ProviderError>;

    fn rate_limit(&self) -> Option<RateLimit> {
        None
    }
}
