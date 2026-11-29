//! OTLP trace export, compiled only with the `telemetry` feature.
//!
//! This module owns the process-wide OpenTelemetry tracer provider. The
//! binary builds it once at startup ([`Telemetry::init`]), wraps it in a
//! `tracing_opentelemetry` layer, and drops it last so the batch processor
//! flushes what is queued.
//!
//! The exporter is deliberately boring:
//!
//! - **Bounded:** the batch processor queue and batch size are fixed constants
//!   (see [`BATCH_QUEUE_SIZE`]), so a slow or missing collector can only drop
//!   spans, never grow a buffer without limit.
//! - **Off in the default build:** the whole module is feature-gated and the
//!   OTel crates are optional dependencies, so a default build neither
//!   compiles nor links them.
//! - **No secrets:** the provider only carries the resource service name; span
//!   attributes are populated by the instrumentation site (the HTTP request
//!   span sets method/route/status — never headers, cookies, or tokens).

use std::time::Duration;

use opentelemetry::trace::TracerProvider as _;
use opentelemetry_otlp::{SpanExporter, WithExportConfig};
use opentelemetry_sdk::trace::{
    BatchConfigBuilder, BatchSpanProcessor, Sampler, SdkTracer, SdkTracerProvider,
};
use opentelemetry_sdk::Resource;

use crate::config::TelemetryConfig;

/// Maximum number of spans buffered before the batch processor starts dropping.
///
/// A bounded queue is a hard requirement: a collector that is down must not
/// let span memory track request volume. 1024 spans is several seconds of
/// traffic at the request rates this server handles.
pub const BATCH_QUEUE_SIZE: usize = 1024;

/// Maximum spans per OTLP export request.
pub const BATCH_EXPORT_SIZE: usize = 256;

/// How often the batch processor wakes up to export a pending batch.
pub const BATCH_SCHEDULED_DELAY: Duration = Duration::from_secs(5);

/// Timeout for one OTLP export request, including connect and response.
pub const EXPORT_TIMEOUT: Duration = Duration::from_secs(10);

/// Timeout for flushing queued spans at shutdown.
pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// Failure to construct the OTLP pipeline at startup.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TelemetryError {
    /// The OTLP HTTP exporter rejected its configuration.
    #[error("failed to build the OTLP span exporter: {detail}")]
    Exporter { detail: String },
}

/// The process-wide tracer provider plus the tracer used by the subscriber.
///
/// Dropping the value shuts the provider down (with [`SHUTDOWN_TIMEOUT`]),
/// which flushes the batch processor. Keep it alive for the whole process.
pub struct Telemetry {
    provider: SdkTracerProvider,
    tracer: SdkTracer,
}

impl Telemetry {
    /// Build the exporter/provider when telemetry is enabled.
    ///
    /// Returns `Ok(None)` when `config.enabled` is `false`: the feature being
    /// compiled in must not create a thread, a queue, or a provider unless the
    /// operator asked for export.
    pub fn init(config: &TelemetryConfig) -> Result<Option<Self>, TelemetryError> {
        if !config.enabled {
            return Ok(None);
        }

        let exporter = SpanExporter::builder()
            .with_http()
            .with_endpoint(config.otlp_endpoint.trim())
            .with_timeout(EXPORT_TIMEOUT)
            .build()
            .map_err(|error| TelemetryError::Exporter {
                detail: error.to_string(),
            })?;

        let batch_config = BatchConfigBuilder::default()
            .with_max_queue_size(BATCH_QUEUE_SIZE)
            .with_max_export_batch_size(BATCH_EXPORT_SIZE)
            .with_scheduled_delay(BATCH_SCHEDULED_DELAY)
            .build();

        let provider = SdkTracerProvider::builder()
            .with_sampler(parent_based_sampler(config.sample_ratio))
            .with_resource(
                Resource::builder()
                    .with_service_name(config.service_name.trim().to_owned())
                    .build(),
            )
            .with_span_processor(
                BatchSpanProcessor::builder(exporter)
                    .with_batch_config(batch_config)
                    .build(),
            )
            .build();

        let tracer = provider.tracer("mariner");
        Ok(Some(Self { provider, tracer }))
    }

    /// A clone of the tracer to hand to the tracing subscriber layer.
    pub fn tracer(&self) -> SdkTracer {
        self.tracer.clone()
    }

    /// Flush every queued span. Returns `false` on an export failure.
    ///
    /// Used by tests and by an explicit shutdown path; dropping the value does
    /// the same thing with a timeout.
    pub fn force_flush(&self) -> bool {
        self.provider.force_flush().is_ok()
    }
}

impl Drop for Telemetry {
    fn drop(&mut self) {
        // Ignore the result: a collector that is already gone must not turn
        // process shutdown into a panic or a non-zero exit.
        let _ = self.provider.shutdown_with_timeout(SHUTDOWN_TIMEOUT);
    }
}

/// Parent-based sampler for a configured root-trace ratio.
///
/// Parent-based is the only sane default for a server: an inbound
/// `traceparent` that was already sampled (or not) keeps its decision, so a
/// remote client cannot get its trace cut in half by our local ratio. Only
/// root traces use the ratio.
fn parent_based_sampler(sample_ratio: f64) -> Sampler {
    // Config validation rejects out-of-range and non-finite values; this
    // guard keeps the invariant local so a future caller cannot build a
    // degenerate sampler.
    let ratio = if sample_ratio.is_finite() {
        sample_ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if ratio >= 1.0 {
        Sampler::ParentBased(Box::new(Sampler::AlwaysOn))
    } else if ratio <= 0.0 {
        Sampler::ParentBased(Box::new(Sampler::AlwaysOff))
    } else {
        Sampler::ParentBased(Box::new(Sampler::TraceIdRatioBased(ratio)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentelemetry::trace::{
        SpanContext, SpanId, SpanKind, TraceContextExt, TraceFlags, TraceId, TraceState,
    };
    use opentelemetry::Context;
    use opentelemetry_sdk::trace::{SamplingDecision, ShouldSample};

    fn trace_id() -> TraceId {
        TraceId::from_bytes([0x11; 16])
    }

    fn sampled_parent() -> Context {
        let parent = SpanContext::new(
            trace_id(),
            SpanId::from_bytes([0x22; 8]),
            TraceFlags::SAMPLED,
            true,
            TraceState::default(),
        );
        Context::new().with_remote_span_context(parent)
    }

    fn unsampled_parent() -> Context {
        let parent = SpanContext::new(
            trace_id(),
            SpanId::from_bytes([0x22; 8]),
            TraceFlags::default(),
            true,
            TraceState::default(),
        );
        Context::new().with_remote_span_context(parent)
    }

    fn decision(sampler: &Sampler, parent: Option<&Context>) -> SamplingDecision {
        sampler
            .should_sample(
                parent,
                trace_id(),
                "http_request",
                &SpanKind::Server,
                &[],
                &[],
            )
            .decision
    }

    #[test]
    fn ratio_one_samples_root_spans() {
        assert_eq!(
            decision(&parent_based_sampler(1.0), None),
            SamplingDecision::RecordAndSample
        );
    }

    #[test]
    fn ratio_zero_drops_root_spans() {
        assert_eq!(
            decision(&parent_based_sampler(0.0), None),
            SamplingDecision::Drop
        );
    }

    #[test]
    fn fractional_ratio_stays_within_the_trace_id_band() {
        // 0.5 is not deterministic per trace id, but it must never panic and
        // must yield a real decision.
        let sampler = parent_based_sampler(0.5);
        let result = decision(&sampler, None);
        assert!(matches!(
            result,
            SamplingDecision::Drop | SamplingDecision::RecordAndSample
        ));
    }

    #[test]
    fn parent_decision_wins_over_the_root_ratio() {
        // A sampled inbound trace is kept even at ratio 0 (the client asked
        // for it), and an unsampled one is dropped even at ratio 1.
        assert_eq!(
            decision(&parent_based_sampler(0.0), Some(&sampled_parent())),
            SamplingDecision::RecordAndSample
        );
        assert_eq!(
            decision(&parent_based_sampler(1.0), Some(&unsampled_parent())),
            SamplingDecision::Drop
        );
    }

    #[test]
    fn out_of_range_ratios_are_clamped() {
        assert_eq!(
            decision(&parent_based_sampler(2.5), None),
            SamplingDecision::RecordAndSample
        );
        assert_eq!(
            decision(&parent_based_sampler(-1.0), None),
            SamplingDecision::Drop
        );
        assert_eq!(
            decision(&parent_based_sampler(f64::NAN), None),
            SamplingDecision::Drop
        );
    }

    #[test]
    fn disabled_config_builds_nothing() {
        let config = TelemetryConfig::default();
        assert!(!config.enabled);
        assert!(
            Telemetry::init(&config)
                .expect("disabled telemetry cannot fail")
                .is_none(),
            "disabled telemetry must not create a provider or background thread"
        );
    }

    #[test]
    fn enabled_config_builds_an_exporter_and_flushes() {
        // No collector runs in CI: the exporter is constructed but never sends
        // a span, so the assertion is that construction succeeds and an empty
        // flush is clean. (An empty batch does not touch the network.)
        let config = TelemetryConfig {
            enabled: true,
            otlp_endpoint: "http://127.0.0.1:4318/v1/traces".to_owned(),
            service_name: "mariner-test".to_owned(),
            sample_ratio: 0.25,
        };
        let telemetry = Telemetry::init(&config)
            .expect("valid endpoint must build")
            .expect("enabled telemetry must produce a provider");
        assert!(telemetry.force_flush(), "empty flush must succeed");
    }

    #[test]
    fn invalid_endpoint_is_rejected() {
        let config = TelemetryConfig {
            enabled: true,
            otlp_endpoint: "not a url".to_owned(),
            service_name: "mariner-test".to_owned(),
            sample_ratio: 1.0,
        };
        assert!(
            matches!(
                Telemetry::init(&config),
                Err(TelemetryError::Exporter { .. })
            ),
            "an invalid OTLP endpoint must be rejected at startup"
        );
    }
}
