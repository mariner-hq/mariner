//! OTLP trace export, compiled only with the `telemetry` feature.
//!
//! The binary builds the process-wide provider once at startup and drops it last so
//! the batch processor flushes. The batch queue is bounded, so a slow collector can
//! only drop spans; the resource carries only the service name (never secrets).

use std::time::Duration;

use opentelemetry::trace::TracerProvider as _;
use opentelemetry_otlp::{SpanExporter, WithExportConfig};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::trace::{
    BatchConfigBuilder, BatchSpanProcessor, Sampler, SdkTracer, SdkTracerProvider,
};

use crate::config::TelemetryConfig;

/// Max spans buffered before the batch processor drops — a hard bound so a down
/// collector cannot make span memory track request volume. 1024 is several seconds
/// of traffic at this server's request rates.
pub const BATCH_QUEUE_SIZE: usize = 1024;

/// Max spans per OTLP export request.
pub const BATCH_EXPORT_SIZE: usize = 256;

pub const BATCH_SCHEDULED_DELAY: Duration = Duration::from_secs(5);

pub const EXPORT_TIMEOUT: Duration = Duration::from_secs(10);

pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// Failure to construct the OTLP pipeline at startup.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TelemetryError {
    #[error("failed to build the OTLP span exporter: {detail}")]
    Exporter { detail: String },
}

/// The process-wide tracer provider plus its tracer. Dropping it shuts the provider
/// down (flushing the batch processor), so keep it alive for the whole process.
pub struct Telemetry {
    provider: SdkTracerProvider,
    tracer: SdkTracer,
}

impl Telemetry {
    /// `Ok(None)` when `config.enabled` is `false`: merely compiling the feature in
    /// must not create a thread, a queue, or a provider.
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

    /// Clone of the tracer for the tracing subscriber layer.
    pub fn tracer(&self) -> SdkTracer {
        self.tracer.clone()
    }

    /// Flush every queued span. Returns `false` on an export failure; dropping the
    /// value does the same with a timeout.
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

/// Parent-based sampler for a configured root-trace ratio: an inbound traceparent
/// keeps its sampled/unsampled decision, so a client's trace is never cut in half by
/// our local ratio. Only root traces use the ratio.
fn parent_based_sampler(sample_ratio: f64) -> Sampler {
    // Config validation already rejects out-of-range values; this guard keeps the
    // invariant local so a future caller cannot build a degenerate sampler.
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
    use opentelemetry::Context;
    use opentelemetry::trace::{
        SpanContext, SpanId, SpanKind, TraceContextExt, TraceFlags, TraceId, TraceState,
    };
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
        // 0.5 is not deterministic per trace id, but it must never panic and must
        // yield a real decision.
        let sampler = parent_based_sampler(0.5);
        let result = decision(&sampler, None);
        assert!(matches!(
            result,
            SamplingDecision::Drop | SamplingDecision::RecordAndSample
        ));
    }

    #[test]
    fn parent_decision_wins_over_the_root_ratio() {
        // A sampled inbound trace is kept even at ratio 0, and an unsampled one is
        // dropped even at ratio 1.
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
        // No collector runs in CI: an empty flush touches no network, so this only
        // proves construction succeeds and the flush is clean.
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
