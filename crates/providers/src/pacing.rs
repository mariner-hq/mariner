//! Token-bucket rate limiting: a background task refills a
//! [`tokio::sync::Semaphore`]'s permits at the configured rate, plus the shared
//! [`ProviderPacerRegistry`] that hands the same limiter to the gateway and a
//! provider's own fan-out.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;

use crate::traits::RateLimit;

/// A token-bucket rate limiter that enforces a per-provider request rate.
/// Callers wait for a permit with [`acquire`](RateLimiter::acquire).
pub struct RateLimiter {
    semaphore: Arc<Semaphore>,
    max_permits: usize,
    refill_task: JoinHandle<()>,
}

impl RateLimiter {
    /// Spawn the background refill task; it is aborted when the limiter drops.
    pub fn new(limit: &RateLimit) -> Self {
        let max_permits = limit.requests as usize;
        let semaphore = Arc::new(Semaphore::new(max_permits));
        let sem = semaphore.clone();
        let refill_interval = limit
            .window
            .checked_div(max_permits as u32)
            .unwrap_or(limit.window);

        let refill_task = tokio::spawn(async move {
            loop {
                tokio::time::sleep(refill_interval).await;
                if sem.available_permits() < max_permits {
                    sem.add_permits(1);
                }
            }
        });

        Self {
            semaphore,
            max_permits,
            refill_task,
        }
    }

    /// Wait until a permit is available, then consume it.
    pub async fn acquire(&self) {
        // The semaphore is owned by this limiter and never closed, so an error
        // means the refill task is gone: skip pacing rather than block forever.
        if let Ok(permit) = self.semaphore.acquire().await {
            permit.forget();
        }
    }

    /// Return the maximum number of permits (requests per window).
    pub fn max_permits(&self) -> usize {
        self.max_permits
    }
}

impl Drop for RateLimiter {
    fn drop(&mut self) {
        self.refill_task.abort();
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
    async fn rate_limiter_drop_aborts_refill_task() {
        let limit = RateLimit {
            requests: 1,
            window: Duration::from_millis(20),
            source: "test",
        };
        let limiter = RateLimiter::new(&limit);
        // The refill task owns a strong reference to the semaphore, so the
        // weak handle only dies once the aborted task actually drops.
        let semaphore = Arc::downgrade(&limiter.semaphore);
        drop(limiter);

        tokio::time::timeout(Duration::from_secs(1), async {
            while semaphore.upgrade().is_some() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("refill task must stop after the limiter is dropped");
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
