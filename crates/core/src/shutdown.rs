//! Root cancellation path for long-lived media work (HLS, remux, transcode,
//! probes), whose ffmpeg/ffprobe children must not outlive the process.
//!
//! `token()` is the signal every owner selects on; `spawn` refuses work once
//! shutdown begins; `shutdown` cancels, waits up to the caller's grace, then
//! aborts stragglers so their `kill_on_drop` child dies with the future.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};
use tokio_util::sync::CancellationToken;

/// Must exceed the per-child stop budget
/// ([`mariner_media::process::DEFAULT_STOP_POLICY`]) so a healthy child reaps
/// inside this window instead of being aborted.
pub const DEFAULT_SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// How long an aborted task gets to drop its future (and its `kill_on_drop`
/// child) before shutdown proceeds regardless.
const ABORT_SETTLE: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShutdownReport {
    /// Counts tasks that returned or panicked inside the grace window.
    pub finished: usize,
    pub aborted: usize,
    /// Aborted tasks still not dropped when the settle window closed; the
    /// runtime drops them at exit.
    pub abandoned: usize,
}

/// Root shutdown signal and tracked long-lived media tasks; cheap to clone.
#[derive(Clone)]
pub struct ShutdownCoordinator {
    inner: Arc<Inner>,
}

struct Inner {
    token: CancellationToken,
    tasks: Mutex<HashMap<u64, TrackedTask>>,
    next_id: AtomicU64,
    shutting_down: AtomicBool,
}

struct TrackedTask {
    label: String,
    /// `None` only between reserving the slot and attaching the handle (the
    /// task may finish first); such a task needs no wait.
    handle: Option<JoinHandle<()>>,
}

/// Removes the slot when the future completes (or is dropped after an abort),
/// so the registry does not grow one entry per HLS session ever served.
struct TaskSlot {
    inner: Arc<Inner>,
    id: u64,
}

impl Drop for TaskSlot {
    fn drop(&mut self) {
        self.inner
            .tasks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.id);
    }
}

impl Default for ShutdownCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl ShutdownCoordinator {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                token: CancellationToken::new(),
                tasks: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(0),
                shutting_down: AtomicBool::new(false),
            }),
        }
    }

    /// The root cancellation token. Long-lived media owners select on it.
    pub fn token(&self) -> CancellationToken {
        self.inner.token.clone()
    }

    pub fn is_shutting_down(&self) -> bool {
        self.inner.shutting_down.load(Ordering::SeqCst)
    }

    /// Registers one long-lived media owner for the shutdown wait. After
    /// shutdown begins the future is dropped unspawned — starting work the
    /// same shutdown would immediately cancel is pointless.
    pub fn spawn<F>(&self, label: impl Into<String>, future: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.try_spawn(label, future);
    }

    /// Callers publishing a shared job need to know whether it has an owner.
    pub(crate) fn try_spawn<F>(&self, label: impl Into<String>, future: F) -> bool
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let label = label.into();
        // Hold the drain lock across reserve → spawn → attach: an immediate
        // finish blocks in TaskSlot::drop until the handle is registered, and a
        // shutdown that wins the lock first refuses the spawn.
        let mut tasks = self
            .inner
            .tasks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.inner.shutting_down.load(Ordering::SeqCst) {
            tracing::debug!(
                task = %label,
                "shutdown in progress; refusing to start long-lived media work"
            );
            return false;
        }

        let slot = TaskSlot {
            inner: self.inner.clone(),
            id,
        };
        let handle = tokio::spawn(async move {
            let _slot = slot;
            future.await;
        });
        tasks.insert(
            id,
            TrackedTask {
                label,
                handle: Some(handle),
            },
        );
        true
    }

    /// Cancels the root token and awaits every registered task with a hard
    /// bound. Idempotent: a second call is a no-op (the first owns teardown).
    pub async fn shutdown(&self, grace: Duration) -> ShutdownReport {
        if self.inner.shutting_down.swap(true, Ordering::SeqCst) {
            return ShutdownReport::default();
        }
        self.inner.token.cancel();

        let tracked: Vec<TrackedTask> = {
            let mut tasks = self
                .inner
                .tasks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            tasks.drain().map(|(_, task)| task).collect()
        };

        let mut report = ShutdownReport::default();
        let deadline = Instant::now() + grace;
        let mut aborted = Vec::new();

        for task in tracked {
            let Some(mut handle) = task.handle else {
                // Finished before its handle was attached: nothing to wait on
                // and no child can still be running.
                report.finished += 1;
                continue;
            };
            match timeout_at(deadline, &mut handle).await {
                Ok(_) => report.finished += 1,
                Err(_) => {
                    tracing::warn!(
                        task = %task.label,
                        grace_ms = grace.as_millis(),
                        "media task did not stop within the shutdown grace; aborting"
                    );
                    report.aborted += 1;
                    aborted.push((task.label, handle));
                }
            }
        }

        if !aborted.is_empty() {
            let settle_deadline = Instant::now() + ABORT_SETTLE;
            for (label, mut handle) in aborted {
                handle.abort();
                if timeout_at(settle_deadline, &mut handle).await.is_err() {
                    report.abandoned += 1;
                    tracing::warn!(
                        task = %label,
                        "aborted media task is still dropping at process exit"
                    );
                }
            }
        }

        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mariner_media::process::StopPolicy;
    use std::sync::atomic::AtomicUsize;

    #[tokio::test]
    async fn shutdown_cancels_and_awaits_cooperative_tasks() {
        let coordinator = ShutdownCoordinator::new();
        let stopped = Arc::new(AtomicUsize::new(0));
        for _ in 0..3 {
            let token = coordinator.token();
            let stopped = stopped.clone();
            coordinator.spawn("cooperative", async move {
                token.cancelled().await;
                stopped.fetch_add(1, Ordering::SeqCst);
            });
        }

        let report = coordinator.shutdown(Duration::from_secs(2)).await;
        assert_eq!(report.finished, 3);
        assert_eq!(report.aborted, 0);
        assert_eq!(stopped.load(Ordering::SeqCst), 3);
        assert!(coordinator.is_shutting_down());
    }

    #[tokio::test]
    async fn shutdown_aborts_a_task_that_ignores_the_token_after_the_grace() {
        let coordinator = ShutdownCoordinator::new();
        coordinator.spawn("stuck", async {
            // Deliberately ignores the token: the coordinator must not wait
            // forever.
            tokio::time::sleep(Duration::from_secs(60)).await;
        });

        let started = Instant::now();
        let report = coordinator.shutdown(Duration::from_millis(100)).await;
        assert_eq!(report.aborted, 1);
        assert_eq!(report.abandoned, 0);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "a stuck task must be bounded by the grace"
        );
    }

    #[tokio::test]
    async fn work_spawned_after_shutdown_is_refused() {
        let coordinator = ShutdownCoordinator::new();
        coordinator.shutdown(Duration::from_millis(50)).await;

        let ran = Arc::new(AtomicBool::new(false));
        let flag = ran.clone();
        coordinator.spawn("late", async move {
            flag.store(true, Ordering::SeqCst);
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !ran.load(Ordering::SeqCst),
            "a task registered during shutdown must never start"
        );
    }

    /// End to end: a task owns a fake ffmpeg child; cancelling the root token
    /// stops and reaps it inside the grace.
    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_reaps_media_children_inside_the_grace() {
        let coordinator = ShutdownCoordinator::new();
        let token = coordinator.token();
        let (pid_tx, pid_rx) = tokio::sync::oneshot::channel();
        coordinator.spawn("fake-ffmpeg", async move {
            let mut child = tokio::process::Command::new("/bin/sh")
                .arg("-c")
                .arg("trap '' TERM; while :; do sleep 0.05; done")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("spawn fake ffmpeg");
            let pid = child.id().expect("child pid");
            let _ = pid_tx.send(pid);
            token.cancelled().await;
            let stopped =
                mariner_media::process::stop_child(&mut child, StopPolicy::default()).await;
            assert!(stopped.is_reaped(), "child must be reaped: {stopped:?}");
        });
        let pid = pid_rx.await.expect("child pid");

        let started = Instant::now();
        let report = coordinator.shutdown(Duration::from_secs(5)).await;
        assert_eq!(report.finished, 1);
        assert_eq!(report.aborted, 0);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the child stop must fit the shutdown grace"
        );
        // SAFETY: probe signal 0 against a pid we spawned; no signal is sent.
        let rc = unsafe { libc::kill(pid as i32, 0) };
        assert_ne!(rc, 0, "no fake ffmpeg may survive the shutdown");
    }

    #[tokio::test]
    async fn completed_tasks_do_not_count_as_pending() {
        let coordinator = ShutdownCoordinator::new();
        let ready = Arc::new(tokio::sync::Notify::new());
        let done = ready.clone();
        coordinator.spawn("quick", async move {
            done.notify_one();
        });
        ready.notified().await;
        // Give the task slot's Drop a moment to deregister.
        tokio::time::sleep(Duration::from_millis(20)).await;

        let report = coordinator.shutdown(Duration::from_millis(10)).await;
        assert_eq!(report.aborted, 0, "a finished task is never aborted");
    }
}
