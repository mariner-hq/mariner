//! Lazy sliding-window rate limiting: at most `requests` calls in any
//! `window`, with no background timers, plus the shared
//! [`ProviderPacerRegistry`] that hands the same limiter to the gateway and a
//! provider's own fan-out.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;

use crate::traits::RateLimit;

/// A lazy sliding-window rate limiter that enforces a per-provider request rate.
/// Callers wait for a slot with [`acquire`](RateLimiter::acquire).
pub struct RateLimiter {
    requests: usize,
    window: Duration,
    /// Admitted call times inside the window, oldest first.
    admitted: Mutex<VecDeque<Instant>>,
}

impl RateLimiter {
    pub fn new(limit: &RateLimit) -> Self {
        Self {
            requests: limit.requests as usize,
            window: limit.window,
            admitted: Mutex::new(VecDeque::new()),
        }
    }

    /// Wait until a slot is available in the sliding window, then consume it.
    pub async fn acquire(&self) {
        if self.requests == 0 {
            return;
        }
        loop {
            let wait = {
                let mut admitted = self
                    .admitted
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let now = Instant::now();
                while admitted
                    .front()
                    .is_some_and(|oldest| now.duration_since(*oldest) >= self.window)
                {
                    admitted.pop_front();
                }
                if admitted.len() < self.requests {
                    admitted.push_back(now);
                    return;
                }
                let oldest = admitted.front().copied().unwrap_or(now);
                (oldest + self.window)
                    .checked_duration_since(now)
                    .unwrap_or(Duration::ZERO)
            };
            tokio::time::sleep(wait).await;
        }
    }

    /// Return the maximum number of requests per window.
    pub fn max_permits(&self) -> usize {
        self.requests
    }
}

/// One shared [`RateLimiter`] per provider name, seeded by that provider's
/// [`RateLimit`] declaration.
///
/// The gateway and any provider-owned fan-out look up the same name here, so
/// they share one bucket instead of each pacing independently.
#[derive(Clone, Default)]
pub struct ProviderPacerRegistry {
    pacers: Arc<Mutex<HashMap<&'static str, Arc<RateLimiter>>>>,
}

impl ProviderPacerRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Return the shared limiter for `name`, creating it from `limit` on first
    /// registration. Later calls for the same name reuse the existing bucket.
    pub fn register(&self, name: &'static str, limit: &RateLimit) -> Arc<RateLimiter> {
        let mut guard = self
            .pacers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .entry(name)
            .or_insert_with(|| Arc::new(RateLimiter::new(limit)))
            .clone()
    }

    /// Look up the shared limiter for `name` without creating one.
    pub fn get(&self, name: &str) -> Option<Arc<RateLimiter>> {
        self.pacers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(name)
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn rate_limiter_acquire_does_not_panic() {
        let limit = RateLimit {
            requests: 5,
            window: Duration::from_secs(1),
            source: "test",
        };
        let limiter = RateLimiter::new(&limit);
        for _ in 0..5 {
            limiter.acquire().await;
        }
    }

    #[tokio::test]
    async fn rate_limiter_single_permit_window() {
        let limit = RateLimit {
            requests: 1,
            window: Duration::from_millis(50),
            source: "test",
        };
        let limiter = RateLimiter::new(&limit);

        let start = tokio::time::Instant::now();
        limiter.acquire().await; // should be immediate
        limiter.acquire().await; // should wait for refill
        let elapsed = start.elapsed();

        // Should have waited at least 50ms
        assert!(
            elapsed >= Duration::from_millis(50),
            "expected at least 50ms, got {elapsed:?}"
        );
    }

    #[tokio::test]
    async fn rate_limiter_zero_requests_produces_divisible_window() {
        // Edge case: checked_div for zero should fall back to full window.
        let limit = RateLimit {
            requests: 0,
            window: Duration::from_secs(1),
            source: "test",
        };
        let limiter = RateLimiter::new(&limit);
        assert_eq!(limiter.max_permits(), 0);
    }

    #[tokio::test]
    async fn rate_limiter_enforces_sliding_window_without_bursts() {
        let limit = RateLimit {
            requests: 2,
            window: Duration::from_millis(80),
            source: "test",
        };
        let limiter = RateLimiter::new(&limit);
        let start = tokio::time::Instant::now();
        limiter.acquire().await;
        limiter.acquire().await;
        limiter.acquire().await;
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(80),
            "third call must wait out the first window, got {elapsed:?}"
        );
    }

    #[tokio::test]
    async fn rate_limiter_does_not_double_burst_across_window_boundary() {
        let limit = RateLimit {
            requests: 1,
            window: Duration::from_millis(80),
            source: "test",
        };
        let limiter = RateLimiter::new(&limit);
        limiter.acquire().await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        let start = tokio::time::Instant::now();
        limiter.acquire().await;
        assert!(
            start.elapsed() >= Duration::from_millis(10),
            "second call must wait for the first call to leave the window"
        );
    }

    #[tokio::test]
    async fn rate_limiter_zero_requests_never_blocks() {
        let limit = RateLimit {
            requests: 0,
            window: Duration::from_secs(1),
            source: "test",
        };
        let limiter = RateLimiter::new(&limit);
        tokio::time::timeout(Duration::from_millis(50), limiter.acquire())
            .await
            .expect("zero requests disables pacing");
    }

    #[tokio::test]
    async fn registry_reuses_the_same_limiter_per_provider_name() {
        let registry = ProviderPacerRegistry::new();
        let limit = RateLimit {
            requests: 2,
            window: Duration::from_secs(1),
            source: "test",
        };
        let first = registry.register("tmdb", &limit);
        let second = registry.register("tmdb", &limit);
        assert!(Arc::ptr_eq(&first, &second));
        assert!(Arc::ptr_eq(
            &first,
            &registry.get("tmdb").expect("registered limiter")
        ));
        assert!(registry.get("missing").is_none());
    }
}
