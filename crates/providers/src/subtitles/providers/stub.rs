//! An in-memory subtitle provider for tests.

use async_trait::async_trait;

use super::super::error::SubtitleProviderError;
use super::super::traits::SubtitleProvider;
use super::super::types::{SubtitleCandidate, SubtitleQuery};

/// Returns configured candidates and a configured payload — no network.
#[derive(Debug, Clone, Default)]
pub struct StubSubtitleProvider {
    candidates: Vec<SubtitleCandidate>,
    payload: Vec<u8>,
}

impl StubSubtitleProvider {
    /// A provider that returns `candidates` from search.
    pub fn with_candidates(candidates: Vec<SubtitleCandidate>) -> Self {
        Self {
            candidates,
            payload: b"1\n00:00:01,000 --> 00:00:03,000\nHello world\n\n".to_vec(),
        }
    }

    /// Override the bytes returned by download.
    pub fn with_payload(mut self, payload: impl Into<Vec<u8>>) -> Self {
        self.payload = payload.into();
        self
    }
}

#[async_trait]
impl SubtitleProvider for StubSubtitleProvider {
    fn name(&self) -> &'static str {
        "stub"
    }

    async fn search(
        &self,
        _query: &SubtitleQuery,
    ) -> Result<Vec<SubtitleCandidate>, SubtitleProviderError> {
        if self.candidates.is_empty() {
            return Err(SubtitleProviderError::NotFound("no results".into()));
        }
        Ok(self.candidates.clone())
    }

    async fn download(
        &self,
        _candidate: &SubtitleCandidate,
    ) -> Result<Vec<u8>, SubtitleProviderError> {
        Ok(self.payload.clone())
    }
}
