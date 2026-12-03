//! Canonical stop signal handed to a job handler.

use tokio_util::sync::CancellationToken;

/// A cheap-to-clone, cooperative cancellation signal. Handlers poll [`is_cancelled`] or await
/// [`cancelled`] in a `select!`; [`cancellation_token`] lets the media layer's subprocess runners
/// stop children with a bounded `SIGTERM`→`SIGKILL` instead of `kill_on_drop`.
#[derive(Clone, Debug)]
pub struct CancelToken {
    token: CancellationToken,
}

impl CancelToken {
    pub fn new() -> Self {
        Self {
            token: CancellationToken::new(),
        }
    }

    /// Ask the run to stop. Idempotent; later calls are no-ops.
    pub fn cancel(&self) {
        self.token.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    pub fn cancellation_token(&self) -> CancellationToken {
        self.token.clone()
    }

    /// Resolves once cancellation is requested; awaiting a token that is never cancelled is
    /// intentional for scheduled runs, which only end by returning.
    pub async fn cancelled(&self) {
        self.token.cancelled().await;
    }
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancel_marks_every_clone() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!token.is_cancelled());
        clone.cancel();
        assert!(token.is_cancelled());
        assert!(token.cancellation_token().is_cancelled());
    }

    #[tokio::test]
    async fn cancelled_resolves_after_the_fact() {
        let token = CancelToken::new();
        token.cancel();
        // Already-cancelled tokens must resolve immediately, not hang.
        tokio::time::timeout(std::time::Duration::from_millis(50), token.cancelled())
            .await
            .expect("already-cancelled token resolves");
    }

    #[tokio::test]
    async fn cancelled_wakes_a_waiter() {
        let token = CancelToken::new();
        let waiter = token.clone();
        let handle = tokio::spawn(async move { waiter.cancelled().await });
        token.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(1), handle)
            .await
            .expect("waiter wakes")
            .expect("join");
    }
}
