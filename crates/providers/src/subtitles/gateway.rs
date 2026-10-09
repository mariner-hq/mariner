//! Subtitle gateway — walks the configured providers and fetches downloads.

use std::collections::HashMap;
use std::sync::Arc;

use super::error::{SubtitleGatewayError, SubtitleProviderError};
use super::traits::SubtitleProvider;
use super::types::{SubtitleCandidate, SubtitleQuery};
use crate::pacing::RateLimiter;

/// The subtitle provider gateway: an ordered list of providers with
/// per-provider pacing.
///
/// Search is user-driven — it returns a ranked list across all providers (a
/// provider that yields nothing falls through; a hard failure aborts), never
/// an auto-selected match. Download dispatches to the candidate's provider.
#[derive(Clone, Default)]
pub struct SubtitleGateway {
    providers: Vec<Arc<dyn SubtitleProvider>>,
    pacers: HashMap<&'static str, Arc<RateLimiter>>,
}

impl SubtitleGateway {
    /// An empty gateway (no providers configured — search returns
    /// [`SubtitleGatewayError::NoProvider`]).
    pub fn new() -> Self {
        Self::default()
    }

    /// Register the providers, in priority order.
    pub fn with_providers(mut self, providers: Vec<Arc<dyn SubtitleProvider>>) -> Self {
        for p in &providers {
            if let Some(limit) = p.rate_limit() {
                self.pacers
                    .entry(p.name())
                    .or_insert_with(|| Arc::new(RateLimiter::new(&limit)));
            }
        }
        self.providers = providers;
        self
    }

    /// Whether any provider is configured.
    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }

    /// The configured provider names, in order.
    pub fn provider_names(&self) -> Vec<String> {
        self.providers.iter().map(|p| p.name().to_owned()).collect()
    }

    async fn pace(&self, name: &str) {
        if let Some(pacer) = self.pacers.get(name) {
            pacer.acquire().await;
        }
    }

    /// Search every provider in order, returning the union of candidates
    /// (deduped by provider + file id). Falls through on `NotFound`; aborts on
    /// a hard provider failure.
    pub async fn search(
        &self,
        query: &SubtitleQuery,
    ) -> Result<Vec<SubtitleCandidate>, SubtitleGatewayError> {
        if self.providers.is_empty() {
            return Err(SubtitleGatewayError::NoProvider);
        }
        let mut candidates: Vec<SubtitleCandidate> = Vec::new();
        for provider in &self.providers {
            self.pace(provider.name()).await;
            match provider.search(query).await {
                Ok(mut found) => candidates.append(&mut found),
                Err(SubtitleProviderError::NotFound(_)) => continue,
                Err(e) => return Err(SubtitleGatewayError::from(e)),
            }
        }
        // Dedupe by (provider, file id). `dedup_by` only removes *adjacent*
        // duplicates, so sort by the key first — otherwise a provider that
        // returns the same file non-adjacently would keep both copies.
        candidates.sort_by(|a, b| {
            (a.provider.as_str(), a.provider_file_id.as_str())
                .cmp(&(b.provider.as_str(), b.provider_file_id.as_str()))
        });
        candidates
            .dedup_by(|a, b| a.provider == b.provider && a.provider_file_id == b.provider_file_id);
        if candidates.is_empty() {
            return Err(SubtitleGatewayError::Exhausted);
        }
        Ok(candidates)
    }

    /// Download the bytes for a candidate, through its owning provider.
    pub async fn download(
        &self,
        candidate: &SubtitleCandidate,
    ) -> Result<Vec<u8>, SubtitleGatewayError> {
        let provider = self
            .providers
            .iter()
            .find(|p| p.name() == candidate.provider)
            .ok_or_else(|| {
                SubtitleGatewayError::ProviderNotConfigured(candidate.provider.clone())
            })?;
        self.pace(provider.name()).await;
        Ok(provider.download(candidate).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subtitles::providers::{NotFoundSubtitleProvider, StubSubtitleProvider};
    use crate::subtitles::types::SubtitleCandidate;

    fn candidate(id: &str) -> SubtitleCandidate {
        SubtitleCandidate {
            provider: "stub".into(),
            provider_file_id: id.into(),
            language: Some("en".into()),
            format: None,
            title: None,
            release_name: None,
            hearing_impaired: false,
            forced: false,
            downloads: None,
            fps: None,
            uploader: None,
            year: None,
        }
    }

    #[tokio::test]
    async fn empty_gateway_returns_no_provider() {
        let gateway = SubtitleGateway::new();
        let err = gateway
            .search(&SubtitleQuery::default())
            .await
            .expect_err("no providers");
        assert!(matches!(err, SubtitleGatewayError::NoProvider));
    }

    #[tokio::test]
    async fn falls_through_not_found_to_the_next_provider() {
        let gateway = SubtitleGateway::new().with_providers(vec![
            Arc::new(NotFoundSubtitleProvider),
            Arc::new(StubSubtitleProvider::with_candidates(vec![candidate("7")])),
        ]);
        let results = gateway
            .search(&SubtitleQuery::default())
            .await
            .expect("search");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_file_id, "7");
    }

    #[tokio::test]
    async fn all_not_found_is_exhausted() {
        let gateway =
            SubtitleGateway::new().with_providers(vec![Arc::new(NotFoundSubtitleProvider)]);
        let err = gateway
            .search(&SubtitleQuery::default())
            .await
            .expect_err("exhausted");
        assert!(matches!(err, SubtitleGatewayError::Exhausted));
    }

    #[tokio::test]
    async fn download_dispatches_to_the_candidate_provider() {
        let gateway = SubtitleGateway::new().with_providers(vec![Arc::new(
            StubSubtitleProvider::with_candidates(vec![candidate("7")]),
        )]);
        let bytes = gateway.download(&candidate("7")).await.expect("download");
        assert!(!bytes.is_empty());
    }

    #[tokio::test]
    async fn dedupes_non_adjacent_duplicates() {
        let gateway = SubtitleGateway::new().with_providers(vec![Arc::new(
            StubSubtitleProvider::with_candidates(vec![
                candidate("7"),
                candidate("9"),
                candidate("7"),
            ]),
        )]);
        let results = gateway
            .search(&SubtitleQuery::default())
            .await
            .expect("search");
        assert_eq!(results.len(), 2, "the repeated file id is removed");
    }

    #[tokio::test]
    async fn unknown_provider_download_is_rejected() {
        let gateway =
            SubtitleGateway::new().with_providers(vec![Arc::new(NotFoundSubtitleProvider)]);
        let err = gateway
            .download(&candidate("7"))
            .await
            .expect_err("rejected");
        assert!(matches!(
            err,
            SubtitleGatewayError::ProviderNotConfigured(_)
        ));
    }
}
