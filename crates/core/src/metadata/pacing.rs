//! Rate-limiting via a token-bucket backed by a [`tokio::sync::Semaphore`].
//!
//! A background task refills permits at the configured rate so that callers
//! can cooperatively pace requests.

use std::sync::Arc;
use tokio::sync::Semaphore;

use crate::metadata::traits::RateLimit;

/// A token-bucket rate limiter that enforces a per-provider request rate.
///
/// Spawns a background tokio task that refills permits at a steady interval.
/// Callers call [`acquire`](RateLimiter::acquire) to wait for a permit.
pub struct RateLimiter {
    semaphore: Arc<Semaphore>,
    max_permits: usize,
}

impl RateLimiter {
    /// Create a new rate limiter from a [`RateLimit`] configuration.
    ///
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
    ///
    /// This is cooperative — callers that hold a permit for too long
    /// reduce the effective rate for other callers.
    pub async fn acquire(&self) {
        // Safety: the semaphore is owned by this RateLimiter and never
        // explicitly closed. If the Arc is dropped (only possible when the
        // background refill task also terminates), we simply skip pacing.
        if let Ok(permit) = self.semaphore.acquire().await {
            permit.forget();
        }
    }

    /// Return the maximum number of permits (requests per window).
    pub fn max_permits(&self) -> usize {
        self.max_permits
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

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
        // First 5 acquires should not block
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
