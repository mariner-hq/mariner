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

    /// Search every provider, returning the union of candidates (deduped by
    /// provider + file id, preserving first-seen order). Providers are queried
    /// **concurrently** — each is independently paced — so the search latency
    /// is the slowest provider, not the sum. Falls through on `NotFound`. A
    /// hard failure in one provider is logged and skipped when another provider
    /// returns results (fail-open to the union); only when every provider fails
    /// without results is the error surfaced.
    pub async fn search(
        &self,
        query: &SubtitleQuery,
    ) -> Result<Vec<SubtitleCandidate>, SubtitleGatewayError> {
        if self.providers.is_empty() {
            return Err(SubtitleGatewayError::NoProvider);
        }
        let results = futures_util::future::join_all(self.providers.iter().map(|provider| async {
            self.pace(provider.name()).await;
            provider.search(query).await
        }))
        .await;

        let mut candidates: Vec<SubtitleCandidate> = Vec::new();
        let mut hard_error: Option<SubtitleProviderError> = None;
        for result in results {
            match result {
                Ok(mut found) => candidates.append(&mut found),
                Err(SubtitleProviderError::NotFound(_)) => continue,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        "subtitle provider failed — continuing with any other results"
                    );
                    hard_error = Some(e);
                }
            }
        }
        // Order-preserving dedupe by (provider, file id). A plain `dedup_by`
        // only removes *adjacent* duplicates, and sorting first would destroy
        // the provider-ranked order the caller may rely on.
        let mut seen: std::collections::HashSet<(String, String)> =
            std::collections::HashSet::new();
        candidates.retain(|c| seen.insert((c.provider.clone(), c.provider_file_id.clone())));
        if candidates.is_empty() {
            return match hard_error {
                Some(e) => Err(SubtitleGatewayError::from(e)),
                None => Err(SubtitleGatewayError::Exhausted),
            };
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
