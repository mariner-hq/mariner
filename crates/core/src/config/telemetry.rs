//! OTLP trace export configuration (optional `telemetry` feature only).
//!
//! Startup-only: this section is read once at boot and is deliberately not
//! exposed through the runtime settings API. On a build without the feature
//! the section does not exist and is silently ignored by serde.

use serde::{Deserialize, Serialize};

use super::ConfigError;

/// OTLP trace export configuration.
///
/// Compiled only with the `telemetry` feature. See `docs/telemetry.md` for the
/// feature, its cost, and the collector endpoint contract.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TelemetryConfig {
    /// Master switch for OTLP trace export.
    ///
    /// When `false` (default) no exporter, provider, or background thread is
    /// created even though the feature is compiled in. When `true` the
    /// process exports spans to [`Self::otlp_endpoint`].
    ///
    /// Default: `false`.
    /// Environment variable: `MARINER_TELEMETRY__ENABLED`
    #[serde(default)]
    pub enabled: bool,

    /// OTLP/HTTP endpoint that receives the exported spans.
    ///
    /// This is the full traces path of the collector (for the standard
    /// collector distribution: `http://127.0.0.1:4318/v1/traces`). HTTPS
    /// endpoints are supported through rustls.
    ///
    /// Default: `http://127.0.0.1:4318/v1/traces`.
    /// Environment variable: `MARINER_TELEMETRY__OTLP_ENDPOINT`
    #[serde(default = "default_otlp_endpoint")]
    pub otlp_endpoint: String,

    /// Value of the OpenTelemetry `service.name` resource attribute.
    ///
    /// Set this per deployment (e.g. `mariner-living-room`) so several
    /// instances sharing one collector remain distinguishable.
    ///
    /// Default: `mariner`.
    /// Environment variable: `MARINER_TELEMETRY__SERVICE_NAME`
    #[serde(default = "default_telemetry_service_name")]
    pub service_name: String,

    /// Fraction of root traces to sample, `0.0`–`1.0`.
    ///
    /// `1.0` (default) records every trace. Sampling is parent-based, so a
    /// sampled client trace keeps all of its server spans and an unsampled
    /// one is dropped consistently at the root.
    ///
    /// Default: `1.0`.
    /// Environment variable: `MARINER_TELEMETRY__SAMPLE_RATIO`
    #[serde(default = "default_sample_ratio")]
    pub sample_ratio: f64,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            otlp_endpoint: default_otlp_endpoint(),
            service_name: default_telemetry_service_name(),
            sample_ratio: default_sample_ratio(),
        }
    }
}

fn default_otlp_endpoint() -> String {
    "http://127.0.0.1:4318/v1/traces".to_owned()
}

fn default_telemetry_service_name() -> String {
    "mariner".to_owned()
}

const fn default_sample_ratio() -> f64 {
    1.0
}

impl TelemetryConfig {
    /// Validate the values that only make sense once the feature is compiled.
    ///
    /// Checks apply only when export is enabled — an unused section must never
    /// block boot, even if an operator left placeholder values in it.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if !self.enabled {
            return Ok(());
        }
        if !self.sample_ratio.is_finite() || !(0.0..=1.0).contains(&self.sample_ratio) {
            return Err(ConfigError::InvalidConfig(format!(
                "telemetry.sample_ratio must be between 0.0 and 1.0, got {}",
                self.sample_ratio
            )));
        }
        let endpoint = self.otlp_endpoint.trim();
        if endpoint.is_empty() {
            return Err(ConfigError::InvalidConfig(
                "telemetry.otlp_endpoint must not be empty when telemetry is enabled".into(),
            ));
        }
        if !(endpoint.starts_with("http://") || endpoint.starts_with("https://")) {
            return Err(ConfigError::InvalidConfig(format!(
                "telemetry.otlp_endpoint must start with http:// or https://, got {endpoint}"
            )));
        }
        if self.service_name.trim().is_empty() {
            return Err(ConfigError::InvalidConfig(
                "telemetry.service_name must not be empty when telemetry is enabled".into(),
            ));
        }
        Ok(())
    }
}
