//! Shared HTTP client construction for metadata providers.

use std::time::Duration;

use crate::ProviderError;

/// The shared HTTP client type. `reqwest::Client` is already `Arc`-based
/// internally and cheaply cloneable, so wrapping it in an `Arc` is pointless.
pub type HttpClient = reqwest::Client;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Build a [`HttpClient`] with the defaults every metadata provider should
/// share (30s timeout, `Mariner/0.1.0` User-Agent, pure-Rust TLS).
///
/// A construction failure is returned as [`ProviderError::ProviderFailure`]
/// rather than panicking — a panic here would crash the process at startup for
/// every provider that depends on this helper.
pub fn build_http_client() -> Result<HttpClient, ProviderError> {
    reqwest::Client::builder()
        .timeout(DEFAULT_TIMEOUT)
        .user_agent("Mariner/0.1.0")
        .build()
        .map_err(|e| ProviderError::ProviderFailure(format!("failed to build HTTP client: {e}")))
}

/// Client for the artwork fetch-through proxy: same defaults, but redirects
/// and the proxy are disabled because the origin URL is provider/admin-
/// influenced and either could reach a private/loopback target (SSRF).
pub fn build_image_http_client() -> Result<HttpClient, ProviderError> {
    build_untrusted_download_client()
}

/// Client for fetching any untrusted, provider-supplied URL (artwork origin or
/// subtitle download link). Callers must validate the URL; this only
/// constrains the transport.
pub fn build_untrusted_download_client() -> Result<HttpClient, ProviderError> {
    reqwest::Client::builder()
        .timeout(DEFAULT_TIMEOUT)
        .user_agent("Mariner/0.1.0")
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| ProviderError::ProviderFailure(format!("failed to build HTTP client: {e}")))
}

/// Client for tests talking to a local wiremock server. `no_proxy` is
/// deliberate: reqwest honours `HTTP(S)_PROXY`, which would route a loopback
/// wiremock request through the proxy and fail instead of reaching the mock.
#[cfg(any(test, feature = "test-utils"))]
#[allow(clippy::expect_used)]
pub fn build_test_http_client() -> HttpClient {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("test HTTP client should build")
}
