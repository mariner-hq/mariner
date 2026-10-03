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
    state: Mutex<State>,
}

#[derive(Debug)]
struct State {
    hits: HashMap<String, VecDeque<Instant>>,
    /// When the stale-key sweep last ran — bounded to once per window.
    last_evict: Instant,
}

/// Hard cap on tracked keys. Reached only under a deliberate key-flood; the
/// map is then cleared (bounding memory) rather than growing without limit.
const MAX_KEYS: usize = 100_000;

/// How many keys may accumulate before an out-of-cycle sweep runs.
const EVICT_THRESHOLD: usize = 1_024;

impl RateLimiter {
    /// A limiter allowing up to `max_attempts` hits per `window` per key.
    pub fn new(window: Duration, max_attempts: u32) -> Self {
        Self {
            window,
            max_attempts,
            state: Mutex::new(State {
                hits: HashMap::new(),
                last_evict: Instant::now(),
            }),
        }
    }

    /// Record a hit for `key`. `Ok(())` when within budget; `Err(retry_after)`
    /// with the seconds until the window opens when exceeded.
    pub fn check(&self, key: &str) -> Result<(), u64> {
        let now = Instant::now();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let cutoff = now - self.window;

        // Evict keys with no live hits: at most once per window, or sooner if
        // the map has grown enough to warrant it. This bounds memory against a
        // key-flood (a fresh username/IP per request) instead of leaking a
        // permanent entry per unseen key.
        let due = now.duration_since(state.last_evict) >= self.window
            || state.hits.len() > EVICT_THRESHOLD;
        if due {
            state.hits.retain(|_, queue| {
                while queue.front().is_some_and(|t| *t < cutoff) {
                    queue.pop_front();
                }
                queue.back().is_some_and(|t| *t >= cutoff)
            });
            state.last_evict = now;
        }
        // Emergency bound: a sustained flood that outruns the sweep cannot grow
        // memory without limit.
        if state.hits.len() > MAX_KEYS {
            tracing::warn!(
                keys = state.hits.len(),
                "rate-limiter key cap hit; resetting"
            );
            state.hits.clear();
        }

        let State { hits, .. } = &mut *state;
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
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.hits.clear();
    }

    /// Number of tracked keys — test-only visibility for the eviction bound.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hits
            .len()
    }
}

/// Extracts the resolved client IP (set by the forwarded-headers middleware:
/// the trusted-proxy client IP when available, otherwise the direct peer) so
/// auth handlers can key the rate limiter on it. `None` only when the
/// connection carried no resolved IP at all.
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

    #[test]
    fn stale_keys_do_not_accumulate_forever() {
        // A distinct key per request must not leak a permanent map entry.
        let limiter = RateLimiter::new(Duration::from_millis(30), 3);
        for i in 0..1_500 {
            assert!(limiter.check(&format!("k{i}")).is_ok());
        }
        assert!(limiter.len() > EVICT_THRESHOLD);
        std::thread::sleep(Duration::from_millis(40));
        // The next check is past the window, so the sweep drops the stale keys.
        assert!(limiter.check("fresh").is_ok());
        assert_eq!(limiter.len(), 1, "only the fresh key survives");
    }
}
