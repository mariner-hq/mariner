//! Error types for subtitle provider operations.

use thiserror::Error;

/// Errors from a single subtitle provider.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SubtitleProviderError {
    #[error("not found: {0}")]
    NotFound(String),

    #[error("invalid credentials: {0}")]
    InvalidCredentials(String),

    /// The provider is rate-limited; the caller should retry later.
    #[error("rate limited: {0}")]
    RateLimited(String),

    #[error("provider failure: {0}")]
    ProviderFailure(String),
}

/// Errors from the subtitle gateway.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SubtitleGatewayError {
    #[error("no subtitle provider configured")]
    NoProvider,

    #[error("all subtitle providers exhausted")]
    Exhausted,

    #[error("subtitle provider aborted: {0}")]
    Aborted(SubtitleProviderError),

    #[error("subtitle provider not configured: {0}")]
    ProviderNotConfigured(String),

    #[error("subtitle download rejected: {0}")]
    DownloadRejected(String),
}

impl From<SubtitleProviderError> for SubtitleGatewayError {
    fn from(e: SubtitleProviderError) -> Self {
        match &e {
            SubtitleProviderError::NotFound(_) => SubtitleGatewayError::Exhausted,
            SubtitleProviderError::ProviderFailure(_)
            | SubtitleProviderError::RateLimited(_)
            | SubtitleProviderError::InvalidCredentials(_) => SubtitleGatewayError::Aborted(e),
        }
    }
}
