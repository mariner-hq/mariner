//! Forwarded-headers middleware.
//!
//! Parses `X-Forwarded-For`, `X-Forwarded-Proto`, and `X-Forwarded-Host`
//! headers — but **only** when the request arrives from a configured
//! trusted proxy.  Headers from untrusted IPs are silently ignored.
//!
//! Resolved values are stored in request extensions so downstream
//! middleware (trace logging) and handlers can access them:
//!
//! - [`ClientIp`] — the real client IP: the trusted proxy's forwarded chain
//!   when the peer is a trusted proxy (rightmost non-trusted hop), otherwise
//!   the direct peer address.
//! - [`ClientScheme`] — `"http"` or `"https"` from `X-Forwarded-Proto`.
//! - [`ClientHost`] — the original `Host` header value from
//!   `X-Forwarded-Host`.

use std::{
    future::Future,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    task::{Context, Poll},
};

use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, Response};
use tower::{Layer, Service};

/// The real client IP, resolved from `X-Forwarded-For` when the request
/// arrived via a trusted proxy, otherwise the direct peer address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientIp(pub IpAddr);

impl std::fmt::Display for ClientIp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The original request scheme (`"http"` or `"https"`), resolved from
/// `X-Forwarded-Proto` when the request arrived via a trusted proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientScheme(pub String);

/// The original `Host` header, resolved from `X-Forwarded-Host` when the
/// request arrived via a trusted proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientHost(pub String);

/// Tower [`Layer`] that installs [`ForwardedHeadersService`].
///
/// Construct with [`ForwardedHeadersLayer::new`], passing the list of
/// proxy IPs whose forwarded headers are trusted.
#[derive(Debug, Clone)]
pub struct ForwardedHeadersLayer {
    trusted_proxies: Vec<IpAddr>,
}

impl ForwardedHeadersLayer {
    /// Create a new layer.
    ///
    /// `trusted_proxies` is the list of reverse-proxy IPs whose
    /// `X-Forwarded-*` headers are honoured.  An empty list means all
    /// forwarded headers are ignored (secure-by-default).
    pub fn new(trusted_proxies: Vec<IpAddr>) -> Self {
        Self { trusted_proxies }
    }
}

impl<S> Layer<S> for ForwardedHeadersLayer {
    type Service = ForwardedHeadersService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        ForwardedHeadersService {
            inner,
            trusted_proxies: self.trusted_proxies.clone(),
        }
    }
}

/// Tower [`Service`] that parses `X-Forwarded-*` headers from trusted
/// proxies and stores the resolved values in request extensions.
#[derive(Debug, Clone)]
pub struct ForwardedHeadersService<S> {
    inner: S,
    trusted_proxies: Vec<IpAddr>,
}

impl<S, ReqBody, ResBody> Service<Request<ReqBody>> for ForwardedHeadersService<S>
where
    S: Service<Request<ReqBody>, Response = Response<ResBody>> + Clone + Send + 'static,
    S::Future: Send + 'static,
    ReqBody: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut req: Request<ReqBody>) -> Self::Future {
        // Resolve the peer address from the ConnectInfo extension that
        // axum inserts when the listener is created with
        // `into_make_service_with_connect_info::<SocketAddr>()`.
        let peer_ip = req
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ci| ci.0.ip());

        if let Some(peer) = peer_ip {
            // Always expose the direct peer so downstream consumers (the auth
            // rate limiter) have a real key even without a trusted proxy; a
            // trusted proxy's `X-Forwarded-For` overrides it below.
            req.extensions_mut().insert(ClientIp(peer));
            if self.trusted_proxies.contains(&peer) {
                if let Some(forwarded) =
                    parse_forwarded_headers(req.headers(), &self.trusted_proxies, peer)
                {
                    req.extensions_mut().insert(ClientIp(forwarded.client_ip));
                    req.extensions_mut().insert(ClientScheme(forwarded.scheme));
                    if let Some(host) = forwarded.host {
                        req.extensions_mut().insert(ClientHost(host));
                    }
                }
            }
        }

        let mut inner = self.inner.clone();
        Box::pin(async move { inner.call(req).await })
    }
}

struct ResolvedForwarded {
    client_ip: IpAddr,
    scheme: String,
    host: Option<String>,
}

/// Parse `X-Forwarded-*` headers from a request.
///
/// Returns `None` when `X-Forwarded-For` is absent or unparseable
/// (the caller should fall back to the direct peer address).
fn parse_forwarded_headers(
    headers: &HeaderMap,
    trusted_proxies: &[IpAddr],
    peer: IpAddr,
) -> Option<ResolvedForwarded> {
    // X-Forwarded-For: client, proxy1, proxy2, ...
    //
    // A client can prepend anything, so the LEFTMOST entry is attacker-
    // controlled. Walk from the RIGHT and take the first address that is not a
    // trusted proxy (and not the direct peer): that is the furthest hop the
    // trusted chain actually observed. A spoofed prefix in the middle/left is
    // never reached.
    //
    // Use get_all() to handle multiple X-Forwarded-For headers
    // (spec-legal per RFC 7230 §3.2.2), joining them with commas.
    let forwarded_for = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(",");
    if forwarded_for.is_empty() {
        return None;
    }
    let client_ip = resolve_client_ip(&forwarded_for, trusted_proxies, peer)?;

    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("http")
        .to_lowercase();

    let host = headers
        .get("x-forwarded-host")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_owned());

    Some(ResolvedForwarded {
        client_ip,
        scheme,
        host,
    })
}

/// The rightmost `X-Forwarded-For` address that is neither a trusted proxy nor
/// the direct peer — i.e. the real client the trusted chain last saw. `None`
/// when every hop is trusted (the caller then uses the peer address).
fn resolve_client_ip(
    forwarded_for: &str,
    trusted_proxies: &[IpAddr],
    peer: IpAddr,
) -> Option<IpAddr> {
    for part in forwarded_for.split(',').rev() {
        let Ok(ip) = part.trim().parse::<IpAddr>() else {
            continue;
        };
        if trusted_proxies.contains(&ip) || ip == peer {
            continue;
        }
        return Some(ip);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        extract::ConnectInfo,
        http::{Request, StatusCode},
        response::IntoResponse,
        routing::get,
        Router,
    };
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use tower::ServiceExt;

    fn trusted_proxy_ip() -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))
    }

    fn client_ip() -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 100))
    }

    /// Build a request with `ConnectInfo` set to the given peer address
    /// and optional forwarded headers.
    fn make_request(
        path: &str,
        peer: SocketAddr,
        forwarded_for: Option<&str>,
        forwarded_proto: Option<&str>,
        forwarded_host: Option<&str>,
    ) -> Request<Body> {
        let mut req = Request::get(path).body(Body::empty()).unwrap();
        req.extensions_mut().insert(ConnectInfo(peer));
        if let Some(ff) = forwarded_for {
            req.headers_mut()
                .insert("x-forwarded-for", ff.parse().unwrap());
        }
        if let Some(fp) = forwarded_proto {
            req.headers_mut()
                .insert("x-forwarded-proto", fp.parse().unwrap());
        }
        if let Some(fh) = forwarded_host {
            req.headers_mut()
                .insert("x-forwarded-host", fh.parse().unwrap());
        }
        req
    }

    /// Handler that returns the resolved client IP (or "0.0.0.0" if absent).
    async fn echo_client_ip(client_ip: Option<axum::Extension<ClientIp>>) -> impl IntoResponse {
        let ip = client_ip
            .map(|ext| ext.0.to_string())
            .unwrap_or_else(|| "0.0.0.0".to_string());
        (StatusCode::OK, ip)
    }

    /// Handler that returns the resolved scheme (or "unknown" if absent).
    async fn echo_scheme(scheme: Option<axum::Extension<ClientScheme>>) -> impl IntoResponse {
        let s = scheme
            .map(|ext| ext.0 .0.clone())
            .unwrap_or_else(|| "unknown".to_string());
        (StatusCode::OK, s)
    }

    fn test_app(trusted_proxies: Vec<IpAddr>) -> Router {
        let layer = ForwardedHeadersLayer::new(trusted_proxies);
        Router::new()
            .route("/ip", get(echo_client_ip))
            .route("/scheme", get(echo_scheme))
            .layer(layer)
    }

    #[tokio::test]
    async fn test_trusted_proxy_resolves_client_ip() {
        let app = test_app(vec![trusted_proxy_ip()]);
        let req = make_request(
            "/ip",
            SocketAddr::new(trusted_proxy_ip(), 443),
            Some(&format!("{}, {}", client_ip(), trusted_proxy_ip())),
            None,
            None,
        );
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        assert_eq!(body.as_ref(), client_ip().to_string().as_bytes());
    }

    #[tokio::test]
    async fn test_leftmost_entry_is_not_trusted() {
        let app = test_app(vec![trusted_proxy_ip()]);
        // The attacker prepends a fake client; the trusted proxy appended the
        // real client to its right. The rightmost non-trusted hop wins.
        let req = make_request(
            "/ip",
            SocketAddr::new(trusted_proxy_ip(), 443),
            Some(&format!(
                "203.0.113.9, {}, {}",
                client_ip(),
                trusted_proxy_ip()
            )),
            None,
            None,
        );
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        assert_eq!(body.as_ref(), client_ip().to_string().as_bytes());
    }

    #[tokio::test]
    async fn test_untrusted_proxy_ignores_forwarded_headers() {
        let app = test_app(vec![trusted_proxy_ip()]);
        let untrusted = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(99, 99, 99, 99)), 443);
        let req = make_request("/ip", untrusted, Some(&client_ip().to_string()), None, None);
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        // The forged header is ignored; the resolved IP falls back to the peer.
        assert_eq!(body.as_ref(), b"99.99.99.99");
    }

    #[tokio::test]
    async fn test_empty_trusted_proxies_ignores_all() {
        let app = test_app(vec![]);
        let req = make_request(
            "/ip",
            SocketAddr::new(trusted_proxy_ip(), 443),
            Some(&client_ip().to_string()),
            None,
            None,
        );
        let resp = app.oneshot(req).await.unwrap();
        let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        // No trusted proxy: the peer address is used, never the header.
        assert_eq!(body.as_ref(), b"10.0.0.1");
    }

    #[tokio::test]
    async fn test_resolves_forwarded_proto() {
        let app = test_app(vec![trusted_proxy_ip()]);
        let req = make_request(
            "/scheme",
            SocketAddr::new(trusted_proxy_ip(), 443),
            Some(&client_ip().to_string()),
            Some("https"),
            None,
        );
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        assert_eq!(body.as_ref(), b"https");
    }

    #[tokio::test]
    async fn test_missing_forwarded_proto_defaults_to_http() {
        let app = test_app(vec![trusted_proxy_ip()]);
        let req = make_request(
            "/scheme",
            SocketAddr::new(trusted_proxy_ip(), 443),
            Some(&client_ip().to_string()),
            None, // no X-Forwarded-Proto
            None,
        );
        let resp = app.oneshot(req).await.unwrap();
        let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
        assert_eq!(body.as_ref(), b"http");
    }
}
