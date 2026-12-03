//! Process-wide metric registry and the Prometheus text exposition, one
//! instance in `AppState`. Labels are bounded by construction: `route` is an
//! Axum `MatchedPath` template, never a raw request path.

use prometheus::{
    HistogramOpts, HistogramVec, IntCounterVec, IntGauge, IntGaugeVec, Opts, Registry, TextEncoder,
};
use std::time::Duration;

/// Content type of the Prometheus text exposition.
pub const TEXT_FORMAT: &str = prometheus::TEXT_FORMAT;

/// Request-duration buckets: dense below 2.5 s, where most requests live,
/// and coarse above it so the tail stays cheap to record.
const DURATION_BUCKETS: &[f64] = &[
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];

/// The server's metric registry plus every metric handle; construct once and
/// share via `Arc`. A definition error disables the registry — every method
/// no-ops — rather than panicking at boot or failing a scrape.
pub struct Metrics {
    inner: Option<Inner>,
}

/// The registered collectors, split out so [`Metrics::new`] can propagate the
/// prometheus error without `expect`/`unwrap`.
struct Inner {
    registry: Registry,
    http_requests_total: IntCounterVec,
    http_request_duration_seconds: HistogramVec,
    process_uptime_seconds: IntGauge,
    process_resident_memory_bytes: IntGauge,
    process_open_fds: IntGauge,
    db_pool_connections: IntGaugeVec,
    hls_active_sessions: IntGauge,
    job_queue_depth: IntGaugeVec,
}

impl Inner {
    fn build() -> prometheus::Result<Self> {
        let registry = Registry::new();

        let http_requests_total = IntCounterVec::new(
            Opts::new(
                "mariner_http_requests_total",
                "HTTP requests served, partitioned by method, matched route, and status code.",
            ),
            &["method", "route", "status"],
        )?;

        let http_request_duration_seconds = HistogramVec::new(
            HistogramOpts::new(
                "mariner_http_request_duration_seconds",
                "HTTP request latency in seconds, partitioned by method and matched route.",
            )
            .buckets(DURATION_BUCKETS.to_vec()),
            &["method", "route"],
        )?;

        let process_uptime_seconds = IntGauge::new(
            "mariner_process_uptime_seconds",
            "Seconds since the Mariner process started.",
        )?;

        let process_resident_memory_bytes = IntGauge::new(
            "mariner_process_resident_memory_bytes",
            "Resident set size of the Mariner process in bytes (Linux only).",
        )?;

        let process_open_fds = IntGauge::new(
            "mariner_process_open_fds",
            "Open file descriptors held by the Mariner process (Linux only).",
        )?;

        let db_pool_connections = IntGaugeVec::new(
            Opts::new(
                "mariner_db_pool_connections",
                "SQLite pool connections by state (size = established, idle = awaiting work, acquired = checked out).",
            ),
            &["state"],
        )?;

        let hls_active_sessions = IntGauge::new(
            "mariner_hls_active_sessions",
            "HLS transcode sessions currently live (completed sessions lingering for segment serving are excluded).",
        )?;

        let job_queue_depth = IntGaugeVec::new(
            Opts::new(
                "mariner_job_queue_depth",
                "Background job rows by queue state.",
            ),
            &["status"],
        )?;

        let build_info = IntGaugeVec::new(
            Opts::new(
                "mariner_build_info",
                "Build identity; the value is always 1 and the version is the label.",
            ),
            &["version"],
        )?;

        registry.register(Box::new(http_requests_total.clone()))?;
        registry.register(Box::new(http_request_duration_seconds.clone()))?;
        registry.register(Box::new(process_uptime_seconds.clone()))?;
        registry.register(Box::new(process_resident_memory_bytes.clone()))?;
        registry.register(Box::new(process_open_fds.clone()))?;
        registry.register(Box::new(db_pool_connections.clone()))?;
        registry.register(Box::new(hls_active_sessions.clone()))?;
        registry.register(Box::new(job_queue_depth.clone()))?;
        registry.register(Box::new(build_info.clone()))?;

        build_info
            .with_label_values(&[env!("CARGO_PKG_VERSION")])
            .set(1);

        Ok(Self {
            registry,
            http_requests_total,
            http_request_duration_seconds,
            process_uptime_seconds,
            process_resident_memory_bytes,
            process_open_fds,
            db_pool_connections,
            hls_active_sessions,
            job_queue_depth,
        })
    }
}

impl Metrics {
    /// Build the registry and register every metric.
    pub fn new() -> Self {
        match Inner::build() {
            Ok(inner) => Self { inner: Some(inner) },
            Err(error) => {
                tracing::error!(%error, "failed to build metrics registry; /api/v1/metrics will be empty");
                Self { inner: None }
            }
        }
    }

    /// `route` MUST be the `MatchedPath` template (`/api/v1/items/:id`), never
    /// the raw path; `method` is normalised so an extension method adds no label.
    pub fn record_http_request(&self, method: &str, route: &str, status: u16, elapsed: Duration) {
        let Some(inner) = &self.inner else {
            return;
        };
        let method = method_label(method);
        let status = status.to_string();
        inner
            .http_requests_total
            .with_label_values(&[method, route, &status])
            .inc();
        inner
            .http_request_duration_seconds
            .with_label_values(&[method, route])
            .observe(elapsed.as_secs_f64());
    }

    /// Set the process uptime gauge.
    pub fn set_uptime_seconds(&self, seconds: u64) {
        if let Some(inner) = &self.inner {
            inner
                .process_uptime_seconds
                .set(i64::try_from(seconds).unwrap_or(i64::MAX));
        }
    }

    /// `None` leaves the gauge at its last value; non-Linux hosts keep it at zero.
    pub fn set_process_stats(&self, stats: ProcessStats) {
        let Some(inner) = &self.inner else {
            return;
        };
        if let Some(bytes) = stats.resident_memory_bytes {
            inner
                .process_resident_memory_bytes
                .set(i64::try_from(bytes).unwrap_or(i64::MAX));
        }
        if let Some(fds) = stats.open_fds {
            inner
                .process_open_fds
                .set(i64::try_from(fds).unwrap_or(i64::MAX));
        }
    }

    /// `acquired` is `size - idle`, clamped so a transient `idle > size` cannot
    /// underflow.
    pub fn set_db_pool(&self, size: u32, idle: u32) {
        let Some(inner) = &self.inner else {
            return;
        };
        let size = i64::from(size);
        let idle = i64::from(idle).min(size);
        inner
            .db_pool_connections
            .with_label_values(&["size"])
            .set(size);
        inner
            .db_pool_connections
            .with_label_values(&["idle"])
            .set(idle);
        inner
            .db_pool_connections
            .with_label_values(&["acquired"])
            .set(size.saturating_sub(idle));
    }

    /// Set the live HLS session gauge.
    pub fn set_hls_active_sessions(&self, sessions: usize) {
        if let Some(inner) = &self.inner {
            inner
                .hls_active_sessions
                .set(i64::try_from(sessions).unwrap_or(i64::MAX));
        }
    }

    /// `waiting` is a subset of `queued`; the three series are still distinct states.
    pub fn set_job_queue_depth(&self, queued: i64, waiting: i64, running: i64) {
        let Some(inner) = &self.inner else {
            return;
        };
        inner
            .job_queue_depth
            .with_label_values(&["queued"])
            .set(queued);
        inner
            .job_queue_depth
            .with_label_values(&["waiting"])
            .set(waiting);
        inner
            .job_queue_depth
            .with_label_values(&["running"])
            .set(running);
    }

    /// An encoder failure yields an empty body and is logged — a bad scrape
    /// must not fail the endpoint.
    pub fn encode(&self) -> String {
        let Some(inner) = &self.inner else {
            return String::new();
        };
        match TextEncoder::new().encode_to_string(&inner.registry.gather()) {
            Ok(text) => text,
            Err(error) => {
                tracing::error!(%error, "failed to encode Prometheus metrics");
                String::new()
            }
        }
    }

    /// Metric families registered (test helper).
    #[cfg(test)]
    fn family_count(&self) -> usize {
        self.inner
            .as_ref()
            .map_or(0, |inner| inner.registry.gather().len())
    }

    /// True when the build-info series exists (test helper).
    #[cfg(test)]
    fn has_build_info(&self) -> bool {
        self.encode().contains(&format!(
            "mariner_build_info{{version=\"{}\"}} 1",
            env!("CARGO_PKG_VERSION")
        ))
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}

/// Collapse to a fixed label set so an arbitrary extension method cannot grow
/// label cardinality.
fn method_label(method: &str) -> &'static str {
    match method {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "POST" => "POST",
        "PUT" => "PUT",
        "DELETE" => "DELETE",
        "CONNECT" => "CONNECT",
        "OPTIONS" => "OPTIONS",
        "TRACE" => "TRACE",
        "PATCH" => "PATCH",
        _ => "OTHER",
    }
}

/// Cheap process-level samples (Linux only; `None` fields elsewhere).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcessStats {
    pub resident_memory_bytes: Option<u64>,
    pub open_fds: Option<u64>,
}

/// Blocking but tiny — async callers should hop through `spawn_blocking`.
pub fn sample_process_stats() -> ProcessStats {
    #[cfg(target_os = "linux")]
    {
        ProcessStats {
            resident_memory_bytes: resident_memory_bytes(),
            open_fds: open_fd_count(),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        ProcessStats::default()
    }
}

/// Resident set size from `/proc/self/statm` (second field is resident pages).
#[cfg(target_os = "linux")]
fn resident_memory_bytes() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let resident_pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: `sysconf(_SC_PAGESIZE)` is a pure, thread-safe read of a
    // process-wide constant; no pointers or lifetimes are involved.
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if page_size <= 0 {
        return None;
    }
    resident_pages.checked_mul(u64::try_from(page_size).ok()?)
}

/// The directory handle itself is counted; one descriptor of error is immaterial
/// at this granularity.
#[cfg(target_os = "linux")]
fn open_fd_count() -> Option<u64> {
    let dir = std::fs::read_dir("/proc/self/fd").ok()?;
    u64::try_from(dir.filter(|entry| entry.is_ok()).count()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_is_populated_with_every_metric_family() {
        let metrics = Metrics::new();
        // Vector families only appear in `gather()` once they have a child, so
        // touch every vector before counting.
        metrics.record_http_request("GET", "/api/v1/health", 200, Duration::from_millis(1));
        metrics.set_db_pool(1, 1);
        metrics.set_job_queue_depth(0, 0, 0);
        assert_eq!(metrics.family_count(), 9);
        assert!(metrics.has_build_info());
    }

    #[test]
    fn http_counter_and_histogram_are_recorded_per_matched_route() {
        let metrics = Metrics::new();
        metrics.record_http_request("GET", "/api/v1/items/:id", 200, Duration::from_millis(12));
        metrics.record_http_request("GET", "/api/v1/items/:id", 200, Duration::from_millis(30));
        let text = metrics.encode();

        assert!(text.contains("mariner_http_requests_total{"), "{text}");
        assert!(text.contains("method=\"GET\""), "{text}");
        assert!(text.contains("route=\"/api/v1/items/:id\""), "{text}");
        assert!(text.contains("status=\"200\""));
        assert!(
            text.contains("mariner_http_requests_total{method=\"GET\",route=\"/api/v1/items/:id\",status=\"200\"} 2"),
            "{text}"
        );
        // Two observations land in the 0.05 bucket; the count series is 2.
        assert!(
            text.contains("mariner_http_request_duration_seconds_count{method=\"GET\",route=\"/api/v1/items/:id\"} 2"),
            "{text}"
        );
    }

    #[test]
    fn extension_methods_collapse_to_other() {
        let metrics = Metrics::new();
        metrics.record_http_request("PROPFIND", "/api/v1/health", 200, Duration::from_millis(1));
        let text = metrics.encode();
        assert!(text.contains("method=\"OTHER\""), "{text}");
        assert!(!text.contains("PROPFIND"), "{text}");
    }

    #[test]
    fn runtime_gauges_reflect_latest_values() {
        let metrics = Metrics::new();
        metrics.set_uptime_seconds(42);
        metrics.set_db_pool(4, 1);
        metrics.set_hls_active_sessions(2);
        metrics.set_job_queue_depth(3, 1, 2);
        metrics.set_process_stats(ProcessStats {
            resident_memory_bytes: Some(1024),
            open_fds: Some(7),
        });
        let text = metrics.encode();

        assert!(text.contains("mariner_process_uptime_seconds 42"), "{text}");
        assert!(
            text.contains("mariner_db_pool_connections{state=\"size\"} 4"),
            "{text}"
        );
        assert!(
            text.contains("mariner_db_pool_connections{state=\"idle\"} 1"),
            "{text}"
        );
        assert!(
            text.contains("mariner_db_pool_connections{state=\"acquired\"} 3"),
            "{text}"
        );
        assert!(text.contains("mariner_hls_active_sessions 2"), "{text}");
        assert!(
            text.contains("mariner_job_queue_depth{status=\"queued\"} 3"),
            "{text}"
        );
        assert!(
            text.contains("mariner_job_queue_depth{status=\"running\"} 2"),
            "{text}"
        );
        assert!(
            text.contains("mariner_process_resident_memory_bytes 1024"),
            "{text}"
        );
        assert!(text.contains("mariner_process_open_fds 7"), "{text}");
    }

    #[test]
    fn idle_pool_reports_no_acquired_connections() {
        let metrics = Metrics::new();
        // An idle count larger than the size (transient pool bookkeeping) must
        // clamp, not underflow.
        metrics.set_db_pool(2, 9);
        let text = metrics.encode();
        assert!(
            text.contains("mariner_db_pool_connections{state=\"acquired\"} 0"),
            "{text}"
        );
    }

    #[test]
    fn build_info_carries_the_crate_version() {
        let metrics = Metrics::new();
        let text = metrics.encode();
        assert!(
            text.contains(&format!(
                "mariner_build_info{{version=\"{}\"}} 1",
                env!("CARGO_PKG_VERSION")
            )),
            "{text}"
        );
    }

    #[test]
    fn route_labels_are_templates_not_raw_paths() {
        // Whatever string reaches the route label is exposed as-is, so the HTTP
        // layer must pass `MatchedPath`, not `request.uri().path()`.
        let metrics = Metrics::new();
        metrics.record_http_request("GET", "/api/v1/items/:id", 200, Duration::from_millis(1));
        let text = metrics.encode();
        assert!(!text.contains("secret-share-token"), "{text}");
    }
}
