//! The subtitle provider trait.

use async_trait::async_trait;

use super::error::SubtitleProviderError;
use super::types::{SubtitleCandidate, SubtitleQuery};
use crate::traits::RateLimit;

/// A pluggable external subtitle source. Implementations are additive adapters
/// that only talk to the network and return plain data — no database, no ffmpeg.
#[async_trait]
pub trait SubtitleProvider: Send + Sync {
    fn name(&self) -> &'static str;

    async fn search(
        &self,
        query: &SubtitleQuery,
    ) -> Result<Vec<SubtitleCandidate>, SubtitleProviderError>;

    async fn download(
        &self,
        candidate: &SubtitleCandidate,
    ) -> Result<Vec<u8>, SubtitleProviderError>;

    fn rate_limit(&self) -> Option<RateLimit> {
        None
    }
}
