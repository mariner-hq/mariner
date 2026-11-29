//! Error types for subtitle provider operations.

use thiserror::Error;

/// Errors from a single subtitle provider.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SubtitleProviderError {
    /// The query produced no results.
    #[error("not found: {0}")]
    NotFound(String),

    /// The provider rejected the credentials (invalid API key).
    #[error("invalid credentials: {0}")]
    InvalidCredentials(String),

    /// The provider is rate-limited; the caller should retry later.
    #[error("rate limited: {0}")]
    RateLimited(String),

    /// A generic provider failure (network, parsing, unexpected status).
    #[error("provider failure: {0}")]
    ProviderFailure(String),
}

/// Errors from the subtitle gateway.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SubtitleGatewayError {
    /// No subtitle provider is configured (or the feature is disabled).
    #[error("no subtitle provider configured")]
    NoProvider,

    /// Every configured provider returned no results.
    #[error("all subtitle providers exhausted")]
    Exhausted,

    /// A provider failed with a non-transient error; the walk aborted.
    #[error("subtitle provider aborted: {0}")]
    Aborted(SubtitleProviderError),

    /// The named provider is not configured.
    #[error("subtitle provider not configured: {0}")]
    ProviderNotConfigured(String),

    /// A downloaded payload was rejected by the safety checks.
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
