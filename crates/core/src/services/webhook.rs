//! Webhook service — admin-managed webhook configs and bounded-retry HTTP
//! delivery.
//!
//! Delivery is fire-and-forget with bounded retry: a down webhook endpoint
//! never blocks or degrades the server. The
//! [`WebhookSubscriber`](crate::event_subscribers::WebhookSubscriber) queries
//! configs and spawns one delivery task per matching URL.

use crate::util;
use crate::{UserId, WebhookConfigId};
use mariner_db::models::webhook_config::{NewWebhookConfig, WebhookConfig};
use mariner_db::models::ModelError;
use mariner_db::write_actor::WriteActorHandle;
use reqwest::Url;
use sqlx::SqlitePool;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use thiserror::Error;

/// Maximum delivery attempts per event (initial + up to 3 retries).
pub const WEBHOOK_MAX_RETRIES: u32 = 3;
/// First retry delay (seconds). Backoff multiplies by 4 per retry: 1s → 4s → 16s.
pub const WEBHOOK_RETRY_BASE_DELAY_SECS: u64 = 1;

/// Errors from the webhook service.
#[derive(Error, Debug)]
pub enum WebhookError {
    /// A repository error surfaced by the underlying query.
    #[error(transparent)]
    Repository(#[from] ModelError),

    /// The supplied URL is not a valid http(s) destination.
    #[error("invalid webhook url: {0}")]
    InvalidUrl(String),

    /// The event_types list must not be empty.
    #[error("webhook event_types must not be empty")]
    InvalidEventTypes,
}

/// Outcome of a webhook test delivery — surfaced to the admin so the Test
/// button actually diagnoses a failure instead of showing a bare "failed".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookTestResult {
    pub delivered: bool,
    /// Why delivery failed (upstream HTTP status or transport error). `None`
    /// on success.
    pub reason: Option<String>,
}

/// Manages webhook configs and delivers event payloads.
#[derive(Clone)]
pub struct WebhookService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    client: reqwest::Client,
    max_retries: u32,
    base_delay_secs: u64,
    /// "At least one enabled config exists" cache. The event subscriber
    /// checks this before running the config query on every published event
    /// — the common case (no webhooks configured) skips the DB hit entirely.
    /// Set at startup, invalidated by the create/delete mutations. A stale
    /// `true` is harmless (the query still runs); only a stale `false` would
    /// drop deliveries, and every mutation that could make it true sets it.
    has_enabled: Arc<AtomicBool>,
    /// SSRF guard on delivery destinations (private/loopback/link-local
    /// targets refused). Always on in production; disabled by a test-only
    /// builder so wiremock (bound to 127.0.0.1) can be used as the target.
    ssrf_guard: bool,
}

impl WebhookService {
    /// Create the service with the default delivery policy (3 retries, 1s base).
    ///
    /// Call [`Self::with_write_actor`] to attach a WriteActor handle before
    /// any write operations are performed.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            client: Self::build_client(),
            max_retries: WEBHOOK_MAX_RETRIES,
            base_delay_secs: WEBHOOK_RETRY_BASE_DELAY_SECS,
            has_enabled: Arc::new(AtomicBool::new(false)),
            ssrf_guard: true,
        }
    }

    /// The delivery client with SSRF hardening: redirects are never followed
    /// (a 3xx is a delivery failure — and redirects are the classic way an
    /// `https` webhook URL bounces into an internal address) and every
    /// attempt is bounded by an explicit timeout so a hung endpoint can't
    /// pin a delivery task.
    fn build_client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_else(|e| {
                tracing::error!(
                    error = %e,
                    "webhook client build failed — falling back to default policy"
                );
                reqwest::Client::new()
            })
    }

    /// Test-only client: no proxy (so wiremock loopback isn't proxied) and a
    /// short timeout. Mirrors `build_client`'s redirect/TLS hardening.
    #[cfg(any(test, feature = "test-utils"))]
    fn build_test_client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    }

    /// Attach a WriteActor handle — all writes route through the actor.
    /// Called from `main.rs` after the actor is spawned.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Override the retry policy — used by tests to keep retry loops fast.
    pub fn with_backoff(mut self, max_retries: u32, base_delay_secs: u64) -> Self {
        self.max_retries = max_retries;
        self.base_delay_secs = base_delay_secs;
        self
    }

    /// Disable the delivery SSRF guard — test-only (wiremock binds loopback).
    /// Production construction never calls this; the guard is always on. Also
    /// swaps in a no-proxy client so wiremock loopback delivery isn't routed
    /// through any ambient `HTTP(S)_PROXY` (reqwest honors those by default,
    /// which breaks loopback mocks with an HTTP 511 on proxied hosts).
    #[cfg(any(test, feature = "test-utils"))]
    pub fn with_ssrf_guard_disabled_for_tests(mut self) -> Self {
        self.ssrf_guard = false;
        self.client = Self::build_test_client();
        self
    }

    /// Create a webhook config for `created_by` (an admin — enforced by the
    /// route layer). Rejects URLs that are not valid http(s) destinations.
    pub async fn create(
        &self,
        url: String,
        event_types: Vec<String>,
        created_by: UserId,
    ) -> Result<WebhookConfig, WebhookError> {
        if Url::parse(&url).is_err() || !(url.starts_with("http://") || url.starts_with("https://"))
        {
            return Err(WebhookError::InvalidUrl(url));
        }
        if event_types.is_empty() {
            return Err(WebhookError::InvalidEventTypes);
        }
        let config = NewWebhookConfig::from_event_types(
            WebhookConfigId::new(),
            url,
            event_types,
            created_by,
            util::now_secs()?,
        );
        let config = mariner_db::models::webhook_config::insert(
            self.write_actor.as_ref().ok_or_else(|| {
                WebhookError::Repository(ModelError::DatabaseError(
                    "write_actor not set — call with_write_actor()".into(),
                ))
            })?,
            &config,
        )
        .await?;
        // A new config could be the first enabled one — wake the subscriber.
        self.has_enabled.store(true, Ordering::Relaxed);
        Ok(config)
    }

    /// List all configs, newest first (includes disabled ones — admins need
    /// to see what exists even if it is not currently firing).
    pub async fn list(&self) -> Result<Vec<WebhookConfig>, WebhookError> {
        Ok(mariner_db::models::webhook_config::find_all(&self.pool).await?)
    }

    /// Delete a config by id. Deleting a nonexistent config is an error so
    /// stale client state is surfaced (404) rather than silently ignored.
    pub async fn delete(&self, id: WebhookConfigId) -> Result<(), WebhookError> {
        let deleted = mariner_db::models::webhook_config::delete_by_id(
            self.write_actor.as_ref().ok_or_else(|| {
                WebhookError::Repository(ModelError::DatabaseError(
                    "write_actor not set — call with_write_actor()".into(),
                ))
            })?,
            id.clone(),
        )
        .await?;
        if !deleted {
            return Err(ModelError::WebhookConfigNotFound(id.to_string()).into());
        }
        // The deleted config may have been the last enabled one — refresh the
        // subscriber's enabled-cache (admin-frequency query, cheap).
        self.refresh_enabled_cache().await?;
        Ok(())
    }

    /// Recompute the "any enabled config" cache from the DB. Called at
    /// startup and after mutations that can flip it to false (delete).
    pub async fn refresh_enabled_cache(&self) -> Result<(), WebhookError> {
        let row: (bool,) =
            sqlx::query_as("SELECT EXISTS(SELECT 1 FROM webhook_configs WHERE enabled = 1)")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| WebhookError::Repository(ModelError::DatabaseError(e.to_string())))?;
        self.has_enabled.store(row.0, Ordering::Relaxed);
        Ok(())
    }

    /// Whether at least one enabled webhook config exists — the subscriber's
    /// cheap pre-check before the per-event config query.
    pub fn has_enabled(&self) -> bool {
        self.has_enabled.load(Ordering::Relaxed)
    }

    /// Find enabled configs subscribed to `event_name` (used by the subscriber).
    pub(crate) async fn find_enabled_for_event(
        &self,
        event_name: &str,
    ) -> Result<Vec<WebhookConfig>, WebhookError> {
        Ok(
            mariner_db::models::webhook_config::find_enabled_for_event(&self.pool, event_name)
                .await?,
        )
    }

    /// Deliver a canned `webhook.test` payload to one config — the admin
    /// Test button. Same delivery path, but no bus publish, no retries: a
    /// single POST; the caller sees delivered/failed plus the failure reason.
    pub async fn send_test(
        &self,
        config_id: WebhookConfigId,
    ) -> Result<WebhookTestResult, WebhookError> {
        let config =
            mariner_db::models::webhook_config::find_by_id(&self.pool, config_id.clone()).await?;
        let payload = serde_json::json!({
            "event": "webhook.test",
            "data": {
                "sent_at": crate::util::now_secs().unwrap_or(0),
            },
        })
        .to_string();
        match self.post(&config, &payload).await {
            Ok(()) => Ok(WebhookTestResult {
                delivered: true,
                reason: None,
            }),
            Err(reason) => {
                tracing::warn!(
                    event = "webhook.test_failed",
                    url = %config.url,
                    error = %reason,
                    "webhook test delivery failed"
                );
                Ok(WebhookTestResult {
                    delivered: false,
                    reason: Some(reason),
                })
            }
        }
    }

    /// Deliver `payload_json` (already serialized and self-describing — includes
    /// its `event` field) to `config.url`, retrying with exponential backoff.
    ///
    /// Returns `true` on first success, `false` if every attempt failed.
    /// Runs inside a `tokio::spawn`'d task so the publisher never waits on
    /// outbound HTTP. The payload is a pre-serialized JSON string so the
    /// subscriber serializes once per event (not once per config) and delivery
    /// avoids a second serde round-trip.
    pub async fn deliver(&self, config: &WebhookConfig, payload_json: &str) -> bool {
        let mut delay_secs = self.base_delay_secs;
        for attempt in 1..=self.max_retries.saturating_add(1) {
            match self.post(config, payload_json).await {
                Ok(()) => return true,
                Err(err) => tracing::warn!(
                    event = "webhook.delivery_failed",
                    url = %config.url,
                    attempt,
                    error = %err,
                    "webhook delivery attempt failed"
                ),
            }
            if attempt <= self.max_retries {
                tokio::time::sleep(std::time::Duration::from_secs(delay_secs)).await;
                delay_secs = delay_secs.saturating_mul(4);
            }
        }
        tracing::warn!(
            event = "webhook.delivery_gave_up",
            url = %config.url,
            "webhook delivery failed after {} attempts",
            self.max_retries.saturating_add(1)
        );
        false
    }

    /// One POST attempt with a pre-serialized JSON body.
    ///
    /// SSRF hardening: the destination host is resolved and every resolved IP
    /// is checked against the private/loopback/link-local/reserved ranges
    /// before the request leaves the process — a webhook URL pointing at
    /// `http://127.0.0.1:…`, `http://169.254.169.254/…`, or `http://[::1]/…`
    /// is refused (the admin surface is trusted, but a typo or a compromised
    /// admin must not be able to poke internal services). Combined with
    /// redirects-disabled and the 10s timeout in [`Self::build_client`], the
    /// delivery client cannot bounce into internal addresses.
    ///
    /// v1 limit: the DNS check is resolve-then-connect, not a pinned
    /// connector — a hostile DNS rebind *between* the check and the connect
    /// could still redirect the connection (documented deferral; pinning the
    /// resolved IP requires a custom connector).
    async fn post(&self, config: &WebhookConfig, payload_json: &str) -> Result<(), String> {
        if self.ssrf_guard {
            let url = reqwest::Url::parse(&config.url).map_err(|e| e.to_string())?;
            check_ssrf_safe(&url).await?;
        }

        let resp = self
            .client
            .post(&config.url)
            .header("content-type", "application/json")
            .body(payload_json.to_owned())
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if resp.status().is_success() {
            Ok(())
        } else {
            // Numeric code only — a full reason-phrase display would leak
            // upstream response detail into the admin UI's failure reason.
            Err(format!("http {}", resp.status().as_u16()))
        }
    }
}

/// True when `ip` is a private / loopback / link-local / reserved address
/// that an outbound webhook must never reach (SSRF guard).
fn is_blocked_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || o[0] == 0 // 0.0.0.0/8 "this network"
                || (o[0] == 100 && (64..=127).contains(&o[1])) // 100.64.0.0/10 CGNAT
                || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24
                || (o[0] == 198 && (18..=19).contains(&o[1])) // 198.18.0.0/15
                || o[0] >= 240 // 240.0.0.0/4 reserved
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unique_local()
                || (v6.segments()[0] & 0xffc0) == 0xfe80 // fe80::/10
                || (v6.segments()[0] == 0x2001 && v6.segments()[1] == 0x0db8) // 2001:db8::/32
                // v4-mapped / -compatible, 6to4 (2002::/16) and NAT64
                // (64:ff9b::/96) all embed a v4 address; decode and re-check
                // so an internal target cannot slip through as v6.
                || embedded_ipv4(v6)
                    .is_some_and(|v4| is_blocked_ip(std::net::IpAddr::V4(v4)))
                // IPv4-mapped IPv6 (e.g. `[::ffff:127.0.0.1]`) must be
                // checked against the embedded v4 address too.
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|v4| is_blocked_ip(std::net::IpAddr::V4(v4)))
        }
    }
}

/// The IPv4 address embedded in a v6 address, if any: IPv4-mapped /
/// IPv4-compatible (delegated to the std method), 6to4 (`2002::/16`), and
/// NAT64 (`64:ff9b::/96`).
fn embedded_ipv4(v6: std::net::Ipv6Addr) -> Option<std::net::Ipv4Addr> {
    let seg = v6.segments();
    if seg[0] == 0x2002 {
        // 6to4: the v4 address is the two 16-bit words after the prefix.
        return Some(std::net::Ipv4Addr::new(
            (seg[1] >> 8) as u8,
            (seg[1] & 0xff) as u8,
            (seg[2] >> 8) as u8,
            (seg[2] & 0xff) as u8,
        ));
    }
    if seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6].iter().all(|w| *w == 0) {
        // NAT64: the v4 address is the last 32 bits.
        return Some(std::net::Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        ));
    }
    v6.to_ipv4()
}

/// Resolve the URL's host and reject it when any resolved address is
/// blocked. Literal-IP URLs resolve to themselves; hostnames resolve via
/// the system resolver. `Err` when the host cannot be resolved or is blocked.
pub(crate) async fn check_ssrf_safe(url: &reqwest::Url) -> Result<(), String> {
    let host = url
        .host_str()
        .ok_or_else(|| "webhook URL has no host".to_owned())?;

    // Literal IP: parse directly (no resolver round-trip). `host_str`
    // keeps the brackets for IPv6, so strip them before parsing.
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return if is_blocked_ip(ip) {
            Err(format!(
                "webhook target {host} is a private/loopback address"
            ))
        } else {
            Ok(())
        };
    }

    // Hostname: resolve and check every address — a host that resolves to
    // any private address (e.g. split-horizon DNS) is refused.
    let addresses = tokio::net::lookup_host((host, url.port_or_known_default().unwrap_or(80)))
        .await
        .map_err(|e| format!("webhook host {host} could not be resolved: {e}"))?;
    let mut any_public = false;
    for addr in addresses {
        if is_blocked_ip(addr.ip()) {
            return Err(format!(
                "webhook target {host} resolves to a private/loopback address"
            ));
        }
        any_public = true;
    }
    if any_public {
        Ok(())
    } else {
        Err(format!("webhook host {host} resolved to no addresses"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn config_with_url(url: &str) -> WebhookConfig {
        WebhookConfig {
            id: WebhookConfigId::new(),
            url: url.to_owned(),
            event_types: "[\"library.scanned\"]".to_owned(),
            created_by: UserId::new(),
            created_at: 1000,
            enabled: true,
        }
    }

    #[test]
    fn ssrf_guard_blocks_private_loopback_and_link_local_targets() {
        use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
        // Private / loopback / link-local / metadata — all must be blocked.
        for ip in [
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)),
            IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)), // cloud metadata
            IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
            IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            IpAddr::V6("fd00::1".parse().unwrap()),
            IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()), // v4-mapped loopback
            IpAddr::V4(Ipv4Addr::new(0, 1, 2, 3)),           // 0.0.0.0/8
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),        // CGNAT 100.64/10
            IpAddr::V4(Ipv4Addr::new(192, 0, 0, 1)),         // 192.0.0.0/24
            IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1)),        // 198.18.0.0/15
            IpAddr::V4(Ipv4Addr::new(240, 0, 0, 1)),         // 240.0.0.0/4
            IpAddr::V6("fe80::1".parse().unwrap()),          // link-local
            IpAddr::V6("2001:db8::1".parse().unwrap()),      // documentation
            IpAddr::V6("2002:7f00:1::".parse().unwrap()),    // 6to4 -> 127.0.0.1
            IpAddr::V6("64:ff9b::7f00:1".parse().unwrap()),  // NAT64 -> 127.0.0.1
        ] {
            assert!(is_blocked_ip(ip), "{ip} must be blocked");
        }
        // Public addresses pass.
        assert!(!is_blocked_ip(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))));
        assert!(!is_blocked_ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
    }

    #[tokio::test]
    async fn ssrf_guard_rejects_literal_private_urls() {
        for url in [
            "http://127.0.0.1:8080/hook",
            "http://169.254.169.254/latest/meta-data/",
            "http://[::1]:8080/hook",
            "http://10.0.0.5/hook",
        ] {
            let parsed = reqwest::Url::parse(url).expect("parse");
            let err = check_ssrf_safe(&parsed).await.expect_err("must be blocked");
            assert!(err.contains("private/loopback"), "{url}: {err}");
        }
        // Public literal IPs pass.
        let public = reqwest::Url::parse("http://8.8.8.8/hook").expect("parse");
        assert!(check_ssrf_safe(&public).await.is_ok());
    }

    #[tokio::test]
    async fn create_rejects_invalid_urls() {
        let db = test_support::test_db().await;
        let service = WebhookService::new(db.pool).with_write_actor(db.handle);

        for bad in ["not-a-url", "ftp://example.com/hook", "http://"] {
            let err = service
                .create(
                    bad.to_owned(),
                    vec!["library.scanned".to_owned()],
                    UserId::new(),
                )
                .await
                .unwrap_err();
            assert!(matches!(err, WebhookError::InvalidUrl(_)), "got: {err}");
        }

        // Empty event_types is also rejected.
        let err = service
            .create("https://example.com/hook".to_owned(), vec![], UserId::new())
            .await
            .unwrap_err();
        assert!(matches!(err, WebhookError::InvalidEventTypes), "got: {err}");
    }

    #[tokio::test]
    async fn create_accepts_http_and_https() {
        let db = test_support::test_db().await;
        let service = WebhookService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let user = test_support::seed_user(&db.handle, "admin", true).await;

        for url in ["https://example.com/hook", "http://localhost:8080/hook"] {
            let created = service
                .create(
                    url.to_owned(),
                    vec!["library.scanned".to_owned()],
                    user.id.clone(),
                )
                .await
                .expect("valid url accepted");
            assert_eq!(created.url, url);
            assert!(created.enabled);
        }
    }

    #[tokio::test]
    async fn deliver_posts_json_and_succeeds_on_2xx() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/hook"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;

        let db = test_support::test_db().await;
        // 0s base delay + 1 retry keeps the test fast even on the failure path.
        let service = WebhookService::new(db.pool)
            .with_write_actor(db.handle)
            .with_backoff(1, 0)
            .with_ssrf_guard_disabled_for_tests();
        let payload_json = r#"{"event":"library.scanned"}"#;

        let ok = service
            .deliver(&config_with_url(&(server.uri() + "/hook")), payload_json)
            .await;
        assert!(ok, "2xx response must count as delivered");
    }

    #[tokio::test]
    async fn deliver_retries_up_to_limit_then_gives_up() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/hook"))
            .respond_with(ResponseTemplate::new(500))
            .expect(4) // initial + 3 retries
            .mount(&server)
            .await;

        let db = test_support::test_db().await;
        // Default policy: 3 retries. 0s base delay keeps the test instant.
        let service = WebhookService::new(db.pool)
            .with_write_actor(db.handle)
            .with_backoff(3, 0)
            .with_ssrf_guard_disabled_for_tests();
        let payload_json = r#"{"event":"library.scanned"}"#;

        let ok = service
            .deliver(&config_with_url(&(server.uri() + "/hook")), payload_json)
            .await;
        assert!(!ok, "persistent 5xx must eventually give up");
    }

    #[tokio::test]
    async fn deliver_stops_retrying_after_first_success() {
        let server = MockServer::start().await;
        // Fail exactly once, then succeed — the loop must stop at the success.
        // Two stacked mocks: the 500 expires after one hit, the 200 takes over.
        Mock::given(method("POST"))
            .and(path("/hook"))
            .respond_with(ResponseTemplate::new(500))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/hook"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;

        let db = test_support::test_db().await;
        let service = WebhookService::new(db.pool)
            .with_write_actor(db.handle)
            .with_backoff(3, 0)
            .with_ssrf_guard_disabled_for_tests();
        let payload_json = r#"{"event":"library.scanned"}"#;

        let ok = service
            .deliver(&config_with_url(&(server.uri() + "/hook")), payload_json)
            .await;
        assert!(ok, "success on the second attempt must end the loop");
    }

    #[tokio::test]
    async fn find_enabled_for_event_filters_by_event_name() {
        let db = test_support::test_db().await;
        let service = WebhookService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let user = test_support::seed_user(&db.handle, "admin", true).await;

        // Three configs, each watching different events.
        service
            .create(
                "https://a.example.com".to_owned(),
                vec!["library.scanned".to_owned()],
                user.id.clone(),
            )
            .await
            .unwrap();
        service
            .create(
                "https://b.example.com".to_owned(),
                vec!["stream.started".to_owned()],
                user.id.clone(),
            )
            .await
            .unwrap();
        service
            .create(
                "https://ab.example.com".to_owned(),
                vec!["library.scanned".to_owned(), "stream.started".to_owned()],
                user.id,
            )
            .await
            .unwrap();

        let scan_configs = service
            .find_enabled_for_event("library.scanned")
            .await
            .unwrap();
        let scan_urls: Vec<&str> = scan_configs.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(
            scan_urls,
            vec!["https://a.example.com", "https://ab.example.com"],
            "library.scanned must only match configs subscribed to it"
        );

        let stream_configs = service
            .find_enabled_for_event("stream.started")
            .await
            .unwrap();
        let stream_urls: Vec<&str> = stream_configs.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(
            stream_urls,
            vec!["https://b.example.com", "https://ab.example.com"],
            "stream.started must only match configs subscribed to it"
        );

        let no_configs = service
            .find_enabled_for_event("no.such.event")
            .await
            .unwrap();
        assert!(no_configs.is_empty(), "unknown event must return empty");
    }
}
