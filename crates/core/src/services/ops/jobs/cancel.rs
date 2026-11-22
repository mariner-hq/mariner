//! Canonical stop signal handed to a job handler.

use std::sync::Arc;

use tokio::sync::watch;

/// A cheap-to-clone, cooperative cancellation signal.
///
/// Handlers either poll [`is_cancelled`](Self::is_cancelled) or await
/// [`cancelled`](Self::cancelled) in a `select!`. Dropping the handler's future
/// kills any child process it owns (the media layer spawns ffmpeg with
/// `kill_on_drop`), so a handler never needs a second cleanup channel.
#[derive(Clone, Debug)]
pub struct CancelToken {
    tx: Arc<watch::Sender<bool>>,
    rx: watch::Receiver<bool>,
}

impl CancelToken {
    /// A fresh, not-yet-cancelled token.
    pub fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self {
            tx: Arc::new(tx),
            rx,
        }
    }

    /// Ask the run to stop. Idempotent; later calls are no-ops.
    pub fn cancel(&self) {
        // No receivers left (the run already finished) is the normal case.
        let _ = self.tx.send(true);
    }

    /// Whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    /// Resolves once cancellation is requested. Awaiting a token that is never
    /// cancelled is intentional for scheduled runs (they only end by returning).
    pub async fn cancelled(&self) {
        let mut rx = self.rx.clone();
        if *rx.borrow() {
            return;
        }
        loop {
            if rx.changed().await.is_err() {
                // The sender is gone with the run — nothing can cancel it now.
                return;
            }
            if *rx.borrow() {
                return;
            }
        }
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
