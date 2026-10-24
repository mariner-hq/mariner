//! Shared HTTP client construction for metadata providers.
//!
//! Future providers are expected to reuse [`build_http_client`] instead of
//! each configuring their own `reqwest::Client` independently.

use std::time::Duration;

use crate::ProviderError;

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
/// constructed (e.g. TLS backend initialisation fails). This is extremely
/// rare with the pure-Rust TLS backend, but panicking would crash the
/// process at startup for every provider that depends on this helper.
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

/// Build the HTTP client for the artwork fetch-through proxy.
///
/// Same defaults as [`build_http_client`] but redirects are disabled: the
/// origin URL is provider/admin-influenced data, so following a redirect could
/// reach a private/loopback target (SSRF). A non-2xx origin response degrades
/// to a 302 back to the stored URL instead.
pub fn build_image_http_client() -> Result<HttpClient, ProviderError> {
    build_untrusted_download_client()
}

/// Build a client for fetching an untrusted, provider-supplied URL (an artwork
/// origin or a subtitle download link).
///
/// Redirects are disabled and the proxy is bypassed: following a redirect (or a
/// proxy) could reach a private/loopback target (SSRF). Callers must validate
/// the URL before fetching — this only constrains the transport.
pub fn build_untrusted_download_client() -> Result<HttpClient, ProviderError> {
    reqwest::Client::builder()
        .timeout(DEFAULT_TIMEOUT)
        .user_agent("Mariner/0.1.0")
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| ProviderError::ProviderFailure(format!("failed to build HTTP client: {e}")))
}

/// Build an HTTP client for tests that talk to a local wiremock server.
///
/// This deliberately disables proxying: `reqwest` honors `HTTP(S)_PROXY` by
/// default, so on machines with those env vars set a loopback wiremock request
/// is routed through the proxy and fails (e.g. HTTP 511) instead of reaching
/// the mock. Tests mock network calls — they must never go through a proxy.
#[cfg(any(test, feature = "test-utils"))]
#[allow(clippy::expect_used)]
pub fn build_test_http_client() -> HttpClient {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("test HTTP client should build")
}
