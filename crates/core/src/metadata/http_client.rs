//! Shared HTTP client construction for metadata providers.
//!
//! MAR-008 and MAR-009 are expected to reuse [`build_http_client`] instead of
//! each configuring their own `reqwest::Client` independently.

use std::time::Duration;

use crate::metadata::ProviderError;

/// A type alias for the shared HTTP client used by all metadata providers.
///
/// Wrapping `reqwest::Client` in `Arc` is unnecessary — `reqwest::Client` is
/// already `Arc`-based internally and cheaply cloneable.
pub type HttpClient = reqwest::Client;

/// Default timeout for provider requests (30 seconds).
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Build a [`HttpClient`] (a `reqwest::Client`) with sensible defaults for
/// metadata provider calls.
///
/// All providers in this project should use this helper rather than
/// constructing their own `reqwest::Client` directly, so that timeouts,
/// TLS settings, and other defaults are consistent across providers.
///
/// # Defaults
///
/// | Setting | Value |
/// |---|---|
/// | Timeout | 30 seconds per request |
/// | User-Agent | `Mariner/0.1.0` |
/// | TLS backend | Pure Rust (no native C TLS dependency) |
/// | HTTP/2 | Enabled (default in reqwest) |
///
/// # Errors
///
/// Returns [`ProviderError::ProviderFailure`] if the HTTP client cannot be
/// constructed (e.g. TLS backend initialisation fails).  This is extremely
/// rare with the pure-Rust TLS backend, but panicking would violate ADR-006 — and worse, would
/// crash the process at startup for every provider that depends on this
/// helper.
///
/// # Returns
///
/// A newly constructed `reqwest::Client` on success.
pub fn build_http_client() -> Result<HttpClient, ProviderError> {
    reqwest::Client::builder()
        .timeout(DEFAULT_TIMEOUT)
        .user_agent("Mariner/0.1.0")
        .build()
        .map_err(|e| ProviderError::ProviderFailure(format!("failed to build HTTP client: {e}")))
}
