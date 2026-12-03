//! Token-bucket rate limiting: a background task refills a
//! [`tokio::sync::Semaphore`]'s permits at the configured rate.

use std::sync::Arc;
use tokio::sync::Semaphore;

use crate::traits::RateLimit;

/// A token-bucket rate limiter that enforces a per-provider request rate.
/// Callers wait for a permit with [`acquire`](RateLimiter::acquire).
pub struct RateLimiter {
    semaphore: Arc<Semaphore>,
    max_permits: usize,
}

impl RateLimiter {
    /// The background refill task runs for the lifetime of the limiter.
    pub fn new(limit: &RateLimit) -> Self {
        let max_permits = limit.requests as usize;
        let semaphore = Arc::new(Semaphore::new(max_permits));
        let sem = semaphore.clone();
        let refill_interval = limit
            .window
            .checked_div(max_permits as u32)
            .unwrap_or(limit.window);

        tokio::spawn(async move {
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
}
