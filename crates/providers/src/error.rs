//! Error types for metadata provider operations.

use thiserror::Error;

/// Errors that can occur when querying a metadata provider.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProviderError {
    #[error("not found: {0}")]
    NotFound(String),

    #[error("ambiguous match: {0}")]
    AmbiguousMatch(String),

    #[error("invalid credentials: {0}")]
    InvalidCredentials(String),

    #[error("provider failure: {0}")]
    ProviderFailure(String),

    #[error("rate limited: {0}")]
    RateLimited(String),
}

/// Errors from the gateway layer — produced by [`Gateway::resolve`].
#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GatewayError {
    #[error("no match provider configured for library type {0:?}")]
    NoMatchProvider(mariner_types::LibraryType),

    #[error("all match providers exhausted for query")]
    Exhausted,

    /// A provider returned candidates but none could be confidently selected.
    /// Never present a maybe-wrong match as correct: nothing is stored and the
    /// item is left for the admin's manual resolve.
    #[error("ambiguous match — no metadata stored; resolve manually")]
    Ambiguous,

    /// A non-transient provider error aborted the pipeline; no further
    /// providers were tried.
    #[error("provider aborted: {0}")]
    Aborted(ProviderError),

    #[error("provider not configured: {0}")]
    ProviderNotConfigured(String),
}

impl From<ProviderError> for GatewayError {
    fn from(e: ProviderError) -> Self {
        match &e {
            ProviderError::NotFound(_) | ProviderError::RateLimited(_) => GatewayError::Exhausted,
            ProviderError::ProviderFailure(_)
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
    fn gateway_error_maps_rate_limited_to_exhausted() {
        assert_eq!(
            GatewayError::from(ProviderError::RateLimited("slow down".into())),
            GatewayError::Exhausted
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
