//! Error types for metadata provider operations.

use thiserror::Error;

/// Errors that can occur when querying a metadata provider.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// The requested item or query produced no results.
    #[error("not found: {0}")]
    NotFound(String),

    /// The query matched multiple equally-plausible results.
    #[error("ambiguous match: {0}")]
    AmbiguousMatch(String),

    /// The provider rejected the credentials (expired token, invalid API key).
    #[error("invalid credentials: {0}")]
    InvalidCredentials(String),

    /// A generic provider-level failure (network, rate-limit, parsing).
    #[error("provider failure: {0}")]
    ProviderFailure(String),

    /// The provider is rate-limited and the caller should retry later.
    #[error("rate limited: {0}")]
    RateLimited(String),
}

/// Errors from the gateway layer — produced by [`Gateway::resolve`].
#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum GatewayError {
    /// No match provider is configured for this library type.
    #[error("no match provider configured for library type {0:?}")]
    NoMatchProvider(crate::models::LibraryType),

    /// All match providers were tried and none returned a result.
    #[error("all match providers exhausted for query")]
    Exhausted,

    /// A provider returned candidates but none could be confidently selected
    /// (multiple equally-plausible results, no year-unique pick). A1 policy:
    /// never present a maybe-wrong match as correct — no metadata is stored
    /// and the item is left for the admin's manual resolve.
    #[error("ambiguous match — no metadata stored; resolve manually")]
    Ambiguous,

    /// A match provider failed with a non-transient error mid-pipeline
    /// (ProviderFailure, RateLimited, InvalidCredentials, AmbiguousMatch).
    /// The gateway aborted — no further providers were tried.
    #[error("provider aborted: {0}")]
    Aborted(ProviderError),

    /// The named provider is not configured as a match provider for this
    /// library type (the health page's manual-resolve modal).
    #[error("provider not configured: {0}")]
    ProviderNotConfigured(String),
}

impl From<ProviderError> for GatewayError {
    fn from(e: ProviderError) -> Self {
        match &e {
            ProviderError::NotFound(_) => GatewayError::Exhausted,
            ProviderError::ProviderFailure(_)
            | ProviderError::RateLimited(_)
            | ProviderError::InvalidCredentials(_)
            | ProviderError::AmbiguousMatch(_) => GatewayError::Aborted(e),
        }
    }
}
