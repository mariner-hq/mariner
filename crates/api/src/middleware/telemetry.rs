//! W3C trace-context propagation and OpenTelemetry request-span enrichment.
//!
//! Compiled only with the `telemetry` feature. The router's request span is
//! created unconditionally (it also drives the structured request log), so
//! this module *enriches* that span rather than adding a second one:
//!
//! - the inbound `traceparent` becomes the span's remote parent, so a client
//!   trace continues in this process;
//! - the route **template** (`MatchedPath`, never the raw path) becomes
//!   `http.route`;
//! - `trace_id`/`span_id` are recorded as span fields so the existing log
//!   lines carry the correlation ids without a second logging stack;
//! - the response status is recorded before the span closes.
//!
//! Everything here is a no-op without an installed OpenTelemetry layer: the
//! feature can be compiled in while `[telemetry] enabled = false`, and the
//! trace-id lookup then returns an empty context.

use axum::http::{HeaderMap, Method, StatusCode};
use opentelemetry::Context;
use opentelemetry::propagation::{Extractor, TextMapPropagator};
use opentelemetry::trace::TraceContextExt;
use opentelemetry_sdk::propagation::TraceContextPropagator;
use tracing::Span;
use tracing_opentelemetry::OpenTelemetrySpanExt;

/// Reads W3C trace headers out of the inbound request header map.
struct HeaderExtractor<'a>(&'a HeaderMap);

impl Extractor for HeaderExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|value| value.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(|key| key.as_str()).collect()
    }
}

/// Extract the W3C trace context from inbound headers.
///
/// Uses the standard `traceparent`/`tracestate` propagator. Missing or
/// malformed headers produce an empty context, which is exactly the "start a
/// new trace" behaviour.
pub fn extract_context(headers: &HeaderMap) -> Context {
    TraceContextPropagator::new().extract(&HeaderExtractor(headers))
}

/// Enrich the request span with the remote parent and HTTP semantic attrs.
///
/// Must run immediately after span creation (before the span is entered or its
/// OpenTelemetry context is read): `set_parent` only applies to a span that has
/// not been built yet.
pub fn enrich_request_span(span: &Span, headers: &HeaderMap, method: &Method, route: Option<&str>) {
    // A malformed or absent traceparent is not an error — it just means this
    // request starts a new trace. The layer may also be absent entirely.
    let _ = span.set_parent(extract_context(headers));

    let route = route.unwrap_or("unmatched");
    // Semantic attributes go straight to the OTel span (`set_attribute`), not
    // through tracing fields: the existing request log already prints the
    // method and path, so duplicating them in every log line would only add
    // noise. `otel.*` fields stay tracing fields because the bridge layer
    // consumes them to build the span itself.
    span.set_attribute("http.route", route.to_owned());
    span.set_attribute("http.method", method.as_str().to_owned());
    span.record("otel.kind", "server");
    span.record(
        "otel.name",
        tracing::field::display(format_args!("{} {}", method.as_str(), route)),
    );

    // Correlation ids for the request log lines. The span guarantees these
    // fields exist (declared `Empty` at creation); without the OpenTelemetry
    // layer `context()` returns an invalid span context and nothing is
    // recorded.
    let context = span.context();
    let span_context = context.span().span_context().clone();
    if span_context.is_valid() {
        span.record("trace_id", tracing::field::display(span_context.trace_id()));
        span.record("span_id", tracing::field::display(span_context.span_id()));
    }
}

/// Record the completed response on the request span.
///
/// Any 5xx marks the span as an OTel error; everything else (including 4xx —
/// a bad client request is not a server failure) is `OK`.
pub fn record_response_status(span: &Span, status: StatusCode) {
    span.set_attribute("http.status_code", i64::from(status.as_u16()));
    if status.is_server_error() {
        span.set_status(opentelemetry::trace::Status::error(String::new()));
    } else {
        span.set_status(opentelemetry::trace::Status::Ok);
    }
}

#[cfg(all(test, feature = "telemetry"))]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::body::Body;
    use axum::http::Request;
    use opentelemetry::trace::TracerProvider as _;
    use opentelemetry::trace::{SpanKind, Status, TraceContextExt};
    use opentelemetry_sdk::error::OTelSdkResult;
    use opentelemetry_sdk::trace::{SdkTracerProvider, SpanData, SpanExporter};
    use tower::util::ServiceExt;
    use tracing_subscriber::layer::SubscriberExt as _;

    use super::*;

    const TRACE_ID: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
    const PARENT_SPAN_ID: &str = "00f067aa0ba902b7";
    const TRACEPARENT: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";

    /// Minimal in-memory exporter — enough to assert what the subscriber
    /// produced without a network call or the SDK's test-only feature.
    #[derive(Debug, Clone, Default)]
    struct TestExporter {
        spans: Arc<Mutex<Vec<SpanData>>>,
    }

    impl TestExporter {
        fn take(&self) -> Vec<SpanData> {
            std::mem::take(&mut self.spans.lock().expect("test exporter lock"))
        }
    }

    impl SpanExporter for TestExporter {
        async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
            self.spans.lock().expect("test exporter lock").extend(batch);
            Ok(())
        }
    }

    fn with_traceparent(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("traceparent", value.parse().expect("valid header value"));
        headers
    }

    #[test]
    fn valid_traceparent_is_extracted() {
        let context = extract_context(&with_traceparent(TRACEPARENT));
        let span_context = context.span().span_context().clone();
        assert!(
            span_context.is_valid(),
            "traceparent must produce a context"
        );
        assert!(span_context.is_remote(), "inbound parent must be remote");
        assert_eq!(span_context.trace_id().to_string(), TRACE_ID);
        assert_eq!(span_context.span_id().to_string(), PARENT_SPAN_ID);
    }

    #[test]
    fn missing_or_malformed_traceparent_starts_a_new_trace() {
        assert!(
            !extract_context(&HeaderMap::new())
                .span()
                .span_context()
                .is_valid(),
            "absent traceparent must not invent a parent"
        );
        assert!(
            !extract_context(&with_traceparent("not-a-traceparent"))
                .span()
                .span_context()
                .is_valid(),
            "malformed traceparent must be ignored"
        );
    }

    async fn test_state() -> crate::AppState {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        let pool = SqlitePoolOptions::new()
            .connect_with(SqliteConnectOptions::new().filename(":memory:"))
            .await
            .expect("in-memory pool creation");
        crate::AppState::new(pool, None)
    }

    fn attribute(span: &SpanData, key: &str) -> Option<String> {
        span.attributes
            .iter()
            .find(|kv| kv.key.as_str() == key)
            .map(|kv| kv.value.to_string())
    }

    /// End-to-end: one real request through the router, exported through the
    /// same layer the binary installs. Proves the span carries the route
    /// template, method, status, trace ids, and the inbound remote parent.
    #[tokio::test]
    async fn request_span_exports_route_method_status_and_remote_parent() {
        let exporter = TestExporter::default();
        let provider = SdkTracerProvider::builder()
            .with_simple_exporter(exporter.clone())
            .build();
        let subscriber = tracing_subscriber::registry()
            .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
        let app = crate::create_router(test_state().await, Vec::new());

        let response = {
            let _guard = tracing::subscriber::set_default(subscriber);
            app.oneshot(
                Request::builder()
                    .uri("/api/v1/health")
                    .header("traceparent", TRACEPARENT)
                    .body(Body::empty())
                    .expect("valid request"),
            )
            .await
            .expect("router is infallible")
        };
        assert_eq!(response.status(), StatusCode::OK);
        // The tracing middleware wraps the response body and keeps the span
        // alive until it is dropped; the span (and its export) only completes
        // after the body goes away.
        drop(response);

        provider.force_flush().expect("flush succeeds");
        let spans = exporter.take();
        let span = spans
            .iter()
            .find(|span| attribute(span, "http.route").is_some())
            .unwrap_or_else(|| {
                panic!(
                    "the request span must be exported; exported names: {:?}",
                    spans
                        .iter()
                        .map(|span| span.name.clone())
                        .collect::<Vec<_>>()
                )
            });

        assert_eq!(span.name, "GET /api/v1/health");
        assert_eq!(
            attribute(span, "http.route").as_deref(),
            Some("/api/v1/health")
        );
        assert_eq!(attribute(span, "http.method").as_deref(), Some("GET"));
        assert_eq!(attribute(span, "http.status_code").as_deref(), Some("200"));
        assert_eq!(span.span_kind, SpanKind::Server);
        assert_eq!(span.status, Status::Ok);
        assert_eq!(span.span_context.trace_id().to_string(), TRACE_ID);
        assert_eq!(span.parent_span_id.to_string(), PARENT_SPAN_ID);
        assert_eq!(
            attribute(span, "trace_id").as_deref(),
            Some(TRACE_ID),
            "the trace id must be recorded as a log-correlation field"
        );
    }
}
