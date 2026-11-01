//! A metadata provider that always returns NotFound — reusable placeholder
//! for when a provider is not configured or unavailable.
//!
//! Part of the public API so both the binary crate and benchmarks can use it
//! without duplicating the implementation.

use async_trait::async_trait;

use crate::error::ProviderError;
use crate::traits::MatchProvider;
use crate::types::{ProviderMetadata, ProviderSearchResult};
use mariner_types::LibraryType;

/// A metadata provider that always returns [`ProviderError::NotFound`].
///
/// Useful as a placeholder when a provider type is not configured (e.g.,
/// no TMDb access token available), or when a benchmark wants a provider
/// that simulates "not found" without network calls.
#[derive(Debug, Clone, Default)]
pub struct NotFoundProvider;

impl NotFoundProvider {
    /// Create a new `NotFoundProvider`.
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl MatchProvider for NotFoundProvider {
    fn name(&self) -> &'static str {
        "not_found"
    }

    async fn search(
        &self,
        _query: &str,
        _media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        Err(ProviderError::NotFound("provider not configured".into()))
    }

    async fn fetch_summary(&self, _provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        Err(ProviderError::NotFound("provider not configured".into()))
    }

    async fn fetch_details(&self, _provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        Err(ProviderError::NotFound("provider not configured".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn not_found_provider_search_returns_not_found() {
        let p = NotFoundProvider::new();
        let err = p.search("anything", &LibraryType::Movie).await.unwrap_err();
        assert!(matches!(err, ProviderError::NotFound(_)));
    }

    #[tokio::test]
    async fn not_found_provider_fetch_details_returns_not_found() {
        let p = NotFoundProvider::new();
        let err = p.fetch_details("any-id").await.unwrap_err();
        assert!(matches!(err, ProviderError::NotFound(_)));
    }

    #[tokio::test]
    async fn not_found_provider_works_through_trait_object() {
        let p: Box<dyn MatchProvider> = Box::new(NotFoundProvider::new());
        let err = p.search("test", &LibraryType::Movie).await.unwrap_err();
        assert!(matches!(err, ProviderError::NotFound(_)));
    }
}
