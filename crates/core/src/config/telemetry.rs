//! OTLP trace export configuration (optional `telemetry` feature only).
//! Startup-only: read once at boot, never exposed through the settings API;
//! without the feature the section is absent and serde ignores it.

use serde::{Deserialize, Serialize};

use super::ConfigError;

/// OTLP trace export configuration (see https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/observability.md for the feature,
/// its cost, and the collector endpoint contract).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TelemetryConfig {
    /// Master switch for OTLP trace export. When `false` no exporter,
    /// provider, or background thread is created; when `true` the process
    /// exports spans to `otlp_endpoint`.
    /// Environment variable: `MARINER_TELEMETRY__ENABLED`
    #[serde(default)]
    pub enabled: bool,

    /// Full OTLP/HTTP traces path of the collector; HTTPS works through rustls.
    /// Environment variable: `MARINER_TELEMETRY__OTLP_ENDPOINT`
    #[serde(default = "default_otlp_endpoint")]
    pub otlp_endpoint: String,

    /// OpenTelemetry `service.name`; set per deployment so instances sharing a
    /// collector stay distinguishable.
    /// Environment variable: `MARINER_TELEMETRY__SERVICE_NAME`
    #[serde(default = "default_telemetry_service_name")]
    pub service_name: String,

    /// Fraction of root traces to sample, `0.0`–`1.0`. Sampling is parent-based,
    /// so a sampled client trace keeps all its server spans and an unsampled
    /// one is dropped consistently at the root.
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
    /// Validate the values that only matter once the feature is compiled; checks
    /// apply only when export is enabled, so an unused section never blocks boot.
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
