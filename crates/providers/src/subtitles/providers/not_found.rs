//! A subtitle provider that always returns `NotFound` — test double.

use async_trait::async_trait;

use super::super::error::SubtitleProviderError;
use super::super::traits::SubtitleProvider;
use super::super::types::{SubtitleCandidate, SubtitleQuery};

/// Always reports no results.
#[derive(Debug, Clone, Default)]
pub struct NotFoundSubtitleProvider;

#[async_trait]
impl SubtitleProvider for NotFoundSubtitleProvider {
    fn name(&self) -> &'static str {
        "not_found"
    }

    async fn search(
        &self,
        _query: &SubtitleQuery,
    ) -> Result<Vec<SubtitleCandidate>, SubtitleProviderError> {
        Err(SubtitleProviderError::NotFound("no results".into()))
    }

    async fn download(
        &self,
        _candidate: &SubtitleCandidate,
    ) -> Result<Vec<u8>, SubtitleProviderError> {
        Err(SubtitleProviderError::NotFound(
            "nothing to download".into(),
        ))
    }
}
