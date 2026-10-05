//! The subtitle provider trait.

use async_trait::async_trait;

use super::error::SubtitleProviderError;
use super::types::{SubtitleCandidate, SubtitleQuery};
use crate::traits::RateLimit;

/// A pluggable external subtitle source.
///
/// Implementations are additive: a new source is one adapter. They only talk
/// to the network and return plain data — no database, no ffmpeg.
#[async_trait]
pub trait SubtitleProvider: Send + Sync {
    /// Human-readable provider name, e.g. "opensubtitles".
    fn name(&self) -> &'static str;

    /// Search for subtitle candidates matching `query`.
    async fn search(
        &self,
        query: &SubtitleQuery,
    ) -> Result<Vec<SubtitleCandidate>, SubtitleProviderError>;

    /// Fetch the subtitle bytes for `candidate`.
    async fn download(
        &self,
        candidate: &SubtitleCandidate,
    ) -> Result<Vec<u8>, SubtitleProviderError>;

    /// Optional rate limit for this provider.
    fn rate_limit(&self) -> Option<RateLimit> {
        None
    }
}
