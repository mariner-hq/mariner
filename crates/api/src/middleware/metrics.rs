//! HTTP RED metrics middleware — one observation per completed request.
//!
//! The layer is applied inside the router (after path matching), so
//! `MatchedPath` is available on the request extensions. That template — not
//! `request.uri().path()` — is the route label: a raw path would put item ids,
//! share tokens, and HLS session ids into labels and make cardinality
//! unbounded.

use axum::body::Body;
use axum::extract::MatchedPath;
use axum::http::Request;
use axum::middleware::Next;
use axum::response::Response;
use mariner_core::metrics::Metrics;
use std::sync::Arc;
use std::time::Instant;

/// Record method/route/status and duration for one request.
///
/// Requests that never matched a route (the SPA fallback) are skipped: there
/// is no bounded route template to attribute them to, and the catch-all
/// `/api/*path` route already covers unmatched API paths.
pub async fn record(metrics: Arc<Metrics>, request: Request<Body>, next: Next) -> Response {
    let route = request.extensions().get::<MatchedPath>().cloned();
    let method = request.method().clone();
    let started = Instant::now();

    let response = next.run(request).await;

    if let Some(route) = route {
        metrics.record_http_request(
            method.as_str(),
            route.as_str(),
            response.status().as_u16(),
            started.elapsed(),
        );
    }
    response
}
