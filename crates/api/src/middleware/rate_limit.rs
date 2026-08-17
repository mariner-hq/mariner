//! In-memory sliding-window rate limiter for the auth endpoints.
//!
//! Online brute force of weak passwords was unbounded (audit finding M19):
//! Argon2id makes *offline* cracking expensive, but a LAN-facing instance
//! with a weak password would fall to a scripted dictionary attack. This
//! limiter bounds login / register / PIN-override attempts per
//! (client IP, account) key.
//!
//! v1 trade-off: single-process, in-memory state — correct for Mariner's
//! single-instance deployment. A multi-instance deployment would need a
//! shared store (deferred, documented).

use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::middleware::ClientIp;

/// Sliding-window attempt limiter keyed by an arbitrary string.
#[derive(Debug)]
pub struct RateLimiter {
    window: Duration,
    max_attempts: u32,
    hits: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl RateLimiter {
    /// A limiter allowing up to `max_attempts` hits per `window` per key.
    pub fn new(window: Duration, max_attempts: u32) -> Self {
        Self {
            window,
            max_attempts,
            hits: Mutex::new(HashMap::new()),
        }
    }

    /// Record a hit for `key`. `Ok(())` when within budget; `Err(retry_after)`
    /// with the seconds until the window opens when exceeded.
    pub fn check(&self, key: &str) -> Result<(), u64> {
        let now = Instant::now();
        let mut hits = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        let cutoff = now - self.window;
        let queue = hits.entry(key.to_owned()).or_default();
        while queue.front().is_some_and(|t| *t < cutoff) {
            queue.pop_front();
        }
        if queue.len() >= self.max_attempts as usize {
            let oldest = *queue.front().expect("len >= max means non-empty");
            let retry_after = (oldest + self.window - now).as_secs();
            return Err(retry_after.max(1));
        }
        queue.push_back(now);
        Ok(())
    }

    /// Forget all recorded hits — used by tests and (potentially) an admin
    /// "unlock" path.
    #[cfg(test)]
    fn reset(&self) {
        self.hits.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Extracts the resolved client IP (set by the forwarded-headers middleware)
/// so auth handlers can key the rate limiter on it. `None` when the request
/// did not carry a resolved IP (e.g. direct connections without the layer).
pub struct ClientIpExtractor(pub Option<std::net::IpAddr>);

#[async_trait::async_trait]
impl axum::extract::FromRequestParts<crate::AppState> for ClientIpExtractor {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &crate::AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(ClientIpExtractor(
            parts.extensions.get::<ClientIp>().map(|c| c.0),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_attempts_within_budget() {
        let limiter = RateLimiter::new(Duration::from_secs(60), 3);
        assert!(limiter.check("a").is_ok());
        assert!(limiter.check("a").is_ok());
        assert!(limiter.check("a").is_ok());
        assert!(limiter.check("a").is_err());
        // A different key is independent.
        assert!(limiter.check("b").is_ok());
    }

    #[test]
    fn window_opens_after_elapsed_time() {
        let limiter = RateLimiter::new(Duration::from_millis(50), 1);
        assert!(limiter.check("a").is_ok());
        assert!(limiter.check("a").is_err());
        std::thread::sleep(Duration::from_millis(60));
        assert!(limiter.check("a").is_ok());
    }

    #[test]
    fn retry_after_is_positive() {
        let limiter = RateLimiter::new(Duration::from_secs(60), 1);
        assert!(limiter.check("a").is_ok());
        match limiter.check("a") {
            Err(retry_after) => assert!(retry_after >= 1),
            Ok(()) => panic!("second attempt must be limited"),
        }
    }

    #[test]
    fn reset_forgets_hits() {
        let limiter = RateLimiter::new(Duration::from_secs(60), 1);
        assert!(limiter.check("a").is_ok());
        assert!(limiter.check("a").is_err());
        limiter.reset();
        assert!(limiter.check("a").is_ok());
    }
}
