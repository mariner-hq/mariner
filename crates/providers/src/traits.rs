//! Provider traits: [`MatchProvider`], [`FieldEnricher`], [`ArtworkFetcher`].
//!
//! Each provider implements one or more of these traits. The gateway
//! dispatches calls to the appropriate trait method based on the operation.

use async_trait::async_trait;
use std::time::Duration;

use crate::error::ProviderError;
use crate::types::{ArtworkResult, ProviderMetadata, ProviderSearchHit, ProviderSearchResult};
use mariner_types::LibraryType;

/// Per-provider rate limit configuration.
#[derive(Debug, Clone)]
pub struct RateLimit {
    /// Maximum number of requests allowed in the window.
    pub requests: u64,
    /// The time window for the request limit.
    pub window: Duration,
    /// Human-readable source of this limit (e.g. "TMDb API docs").
    pub source: &'static str,
}

/// A provider that can search for and fetch metadata for media items.
#[async_trait]
pub trait MatchProvider: Send + Sync {
    /// Human-readable name of this provider (e.g. "TMDb", "MusicBrainz").
    fn name(&self) -> &'static str;

    /// Search for media matching `query`, scoped to the given `library_type`.
    async fn search(
        &self,
        query: &str,
        library_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError>;

    /// Search with the optional display fields the provider already returns
    /// in its search payload. Defaults to [`Self::search`] with no extras;
    /// providers whose search response includes a synopsis/artwork override
    /// this so the request explorer does not need a detail fetch per result.
    async fn search_with_details(
        &self,
        query: &str,
        library_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchHit>, ProviderError> {
        Ok(self
            .search(query, library_type)
            .await?
            .into_iter()
            .map(ProviderSearchHit::from)
            .collect())
    }

    /// Fetch full metadata for the item identified by `provider_id`.
    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError>;

    /// Fetch only the display summary used when a request is submitted
    /// (title/year/overview/poster/runtime/date/rating).
    ///
    /// The default is deliberately a **loud failure**, not a call to
    /// [`Self::fetch_details`]: defaulting to the full fetch would silently
    /// reintroduce the credits/people fan-out the request snapshot forbids.
    /// Request-capable providers override it with their one-call summary.
    async fn fetch_summary(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        Err(ProviderError::ProviderFailure(format!(
            "provider does not implement the request display summary ({provider_id})"
        )))
    }

    /// Return `id` in canonical scoped form for this provider — e.g. TMDB
    /// returns `tmdb-movie-<id>` for a movie library. If `id` already carries
    /// this provider's prefix(es) for any media type, it is returned unchanged
    /// (a scoped id is unambiguous). Providers without a per-media-type prefix
    /// keep the default identity implementation.
    fn canonical_provider_id(&self, id: &str, _library_type: &LibraryType) -> String {
        id.to_owned()
    }

    /// Optional rate limit for this provider.
    fn rate_limit(&self) -> Option<RateLimit> {
        None
    }
}

/// A provider that can enrich existing metadata with additional fields.
#[async_trait]
pub trait FieldEnricher: Send + Sync {
    /// Human-readable name of this provider (e.g. "Wikipedia").
    fn name(&self) -> &'static str;

    /// Whether this enricher has work to do for the given metadata.
    ///
    /// The gateway skips pacing and calling entirely when this returns
    /// `false` — a rate-limited enricher must not tax items it would skip
    /// anyway (e.g. Wikipedia when the match provider already supplied an
    /// overview), because its pace would serialize the whole enrichment
    /// pipeline at the enricher's rate. Must mirror the conditions under
    /// which [`enrich`](Self::enrich) does real work.
    fn needs_enrichment(&self, _metadata: &ProviderMetadata, _library_type: &LibraryType) -> bool {
        true
    }

    /// Enrich the given `metadata` in-place with additional data.
    async fn enrich(
        &self,
        metadata: &mut ProviderMetadata,
        library_type: &LibraryType,
    ) -> Result<(), ProviderError>;

    /// Optional rate limit for this provider.
    fn rate_limit(&self) -> Option<RateLimit> {
        None
    }
}

/// A provider that can fetch artwork for a matched item.
#[async_trait]
pub trait ArtworkFetcher: Send + Sync {
    /// Human-readable name of this provider (e.g. "Fanart.tv").
    fn name(&self) -> &'static str;

    /// Fetch artwork images for the item identified by `provider_id`.
    async fn fetch_artwork(&self, provider_id: &str) -> Result<Vec<ArtworkResult>, ProviderError>;

    /// Optional rate limit for this provider.
    fn rate_limit(&self) -> Option<RateLimit> {
        None
    }
}
