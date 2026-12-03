//! Webhook service — admin-managed configs and bounded-retry HTTP delivery.
//! Delivery is fire-and-forget: a down endpoint never blocks the server.

use crate::util;
use crate::{UserId, WebhookConfigId};
use mariner_db::models::ModelError;
use mariner_db::models::webhook_config::{self, NewWebhookConfig, WebhookConfig};
use mariner_db::write_actor::WriteActorHandle;
use mariner_providers::net_safety::check_ssrf_safe;
use reqwest::Url;
use sqlx::SqlitePool;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use thiserror::Error;

/// Maximum delivery attempts per event (initial + up to 3 retries).
pub const WEBHOOK_MAX_RETRIES: u32 = 3;
/// First retry delay (seconds). Backoff multiplies by 4 per retry: 1s → 4s → 16s.
pub const WEBHOOK_RETRY_BASE_DELAY_SECS: u64 = 1;

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum WebhookError {
    #[error(transparent)]
    Repository(#[from] ModelError),

    #[error("invalid webhook url: {0}")]
    InvalidUrl(String),

    #[error("webhook event_types must not be empty")]
    InvalidEventTypes,
}

/// Outcome of a test delivery — the Test button can show why it failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookTestResult {
    pub delivered: bool,
    /// Why delivery failed (HTTP status or transport error); `None` on success.
    pub reason: Option<String>,
}

#[derive(Clone)]
pub struct WebhookService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    client: reqwest::Client,
    max_retries: u32,
    base_delay_secs: u64,
    /// "Any enabled config" cache the subscriber checks before its per-event query,
    /// so the no-webhooks case skips the DB. A stale `true` is harmless; only a stale
    /// `false` would drop deliveries, and every mutation that could set true does.
    has_enabled: Arc<AtomicBool>,
    /// SSRF guard on destinations (private/loopback/link-local refused); tests only.
    ssrf_guard: bool,
}

impl WebhookService {
    /// Default policy: 3 retries, 1s base; attach a WriteActor before writing.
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

    /// The delivery client with SSRF hardening: redirects are never followed (a 3xx
    /// is a failure — the classic bounce into an internal address) and every attempt
    /// has an explicit timeout.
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

    /// Test-only client: no proxy (wiremock loopback) plus the same TLS hardening.
    #[cfg(any(test, feature = "test-utils"))]
    fn build_test_client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    pub fn with_backoff(mut self, max_retries: u32, base_delay_secs: u64) -> Self {
        self.max_retries = max_retries;
        self.base_delay_secs = base_delay_secs;
        self
    }

    /// Disable the SSRF guard and use a no-proxy client — test-only (wiremock binds
    /// loopback); reqwest otherwise honours `HTTP(S)_PROXY` and mock calls get a 511.
    #[cfg(any(test, feature = "test-utils"))]
    pub fn with_ssrf_guard_disabled_for_tests(mut self) -> Self {
        self.ssrf_guard = false;
        self.client = Self::build_test_client();
        self
    }

    /// Create a config for `created_by`; rejects non-http(s) URLs and empty events.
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

    pub async fn list(&self) -> Result<Vec<WebhookConfig>, WebhookError> {
        Ok(mariner_db::models::webhook_config::find_all(&self.pool).await?)
    }

    /// Delete by id; a missing id errors so stale client state surfaces as a 404.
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
        // The deleted config may have been the last enabled one — refresh the cache.
        self.refresh_enabled_cache().await?;
        Ok(())
    }

    /// Recompute the "any enabled config" cache; called at startup and on delete.
    pub async fn refresh_enabled_cache(&self) -> Result<(), WebhookError> {
        let enabled = webhook_config::has_enabled(&self.pool)
            .await
            .map_err(WebhookError::Repository)?;
        self.has_enabled.store(enabled, Ordering::Relaxed);
        Ok(())
    }

    pub fn has_enabled(&self) -> bool {
        self.has_enabled.load(Ordering::Relaxed)
    }

    pub(crate) async fn find_enabled_for_event(
        &self,
        event_name: &str,
    ) -> Result<Vec<WebhookConfig>, WebhookError> {
        Ok(
            mariner_db::models::webhook_config::find_enabled_for_event(&self.pool, event_name)
                .await?,
        )
    }

    /// Deliver a canned `webhook.test` payload: one POST, no retries, returns why.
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

    /// Deliver `payload_json` (pre-serialized, includes its `event`) with exponential
    /// backoff; `true` on first success. Runs in a `tokio::spawn` task so the publisher
    /// never waits on outbound HTTP; the payload is serialized once per event.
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

    /// One POST attempt with a pre-serialized JSON body. The host is resolved and
    /// every IP checked against the private/loopback/link-local/reserved ranges
    /// before the request leaves the process, so a webhook URL cannot poke internal
    /// services; redirects are off and the timeout is 10s. v1 limit: the check is
    /// resolve-then-connect, so a hostile DNS rebind could still redirect.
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
            // Numeric code only — a reason phrase would leak upstream detail.
            Err(format!("http {}", resp.status().as_u16()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use mariner_providers::net_safety::is_blocked_ip;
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
            IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),         // multicast 224.0.0.0/4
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
        // Fail once then succeed — the loop must stop at the success; two stacked
        // mocks let the 500 expire after one hit and hand over to the 200.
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
