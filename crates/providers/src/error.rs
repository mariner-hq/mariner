//! Error types for metadata provider operations.

use thiserror::Error;

/// Errors that can occur when querying a metadata provider.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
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
#[non_exhaustive]
pub enum GatewayError {
    /// No match provider is configured for this library type.
    #[error("no match provider configured for library type {0:?}")]
    NoMatchProvider(mariner_types::LibraryType),

    /// All match providers were tried and none returned a result.
    #[error("all match providers exhausted for query")]
    Exhausted,

    /// A provider returned candidates but none could be confidently selected
    /// (multiple equally-plausible results, no year-unique pick). Never
    /// present a maybe-wrong match as correct — no metadata is stored and
    /// the item is left for the admin's manual resolve.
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

#[cfg(test)]
mod tests {
    use super::*;
    use mariner_types::LibraryType;

    #[test]
    fn provider_error_display_is_stable() {
        assert_eq!(
            ProviderError::NotFound("query".into()).to_string(),
            "not found: query"
        );
        assert_eq!(
            ProviderError::AmbiguousMatch("two results".into()).to_string(),
            "ambiguous match: two results"
        );
        assert_eq!(
            ProviderError::InvalidCredentials("expired".into()).to_string(),
            "invalid credentials: expired"
        );
        assert_eq!(
            ProviderError::ProviderFailure("network".into()).to_string(),
            "provider failure: network"
        );
        assert_eq!(
            ProviderError::RateLimited("slow down".into()).to_string(),
            "rate limited: slow down"
        );
    }

    #[test]
    fn gateway_error_display_is_stable() {
        assert_eq!(
            GatewayError::NoMatchProvider(LibraryType::Movie).to_string(),
            "no match provider configured for library type Movie"
        );
        assert_eq!(
            GatewayError::Exhausted.to_string(),
            "all match providers exhausted for query"
        );
        assert_eq!(
            GatewayError::Ambiguous.to_string(),
            "ambiguous match — no metadata stored; resolve manually"
        );
        assert_eq!(
            GatewayError::ProviderNotConfigured("tmdb".into()).to_string(),
            "provider not configured: tmdb"
        );
    }
}
