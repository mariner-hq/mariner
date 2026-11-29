//! The root cancellation path for long-lived media work.
//!
//! A graceful shutdown has to stop more than the HTTP server: HLS producers,
//! remux jobs, direct-transcode streams and probes own ffmpeg/ffprobe
//! children that can otherwise outlive the process (or keep it alive). This
//! module supplies the one signal every such owner observes and a registry
//! that lets the binary await them with a hard bound.
//!
//! # Contract
//!
//! - [`ShutdownCoordinator::token`] is the root [`CancellationToken`]. Every
//!   long-lived media task selects on it, stops accepting new work, and stops
//!   its child through [`mariner_media::process::stop_child`] — `SIGTERM`,
//!   then a bounded `SIGKILL`.
//! - [`ShutdownCoordinator::spawn`] registers the owning task so
//!   [`ShutdownCoordinator::shutdown`] can await it. Tasks spawned while a
//!   shutdown is in progress are refused (their future is dropped before it
//!   starts, so no child is ever spawned into a dying process).
//! - [`ShutdownCoordinator::shutdown`] cancels the token, waits up to the
//!   caller's grace for every registered task, then aborts the stragglers.
//!   Aborting drops their futures, which `kill_on_drop` turns into a
//!   `SIGKILL` — the shutdown itself never waits without a bound.
//!
//! The binary calls this after the queue has drained and before the write
//! actor stops (queue → children → write actor → WAL checkpoint).

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};
use tokio_util::sync::CancellationToken;

/// Default time the binary allows registered media tasks to finish stopping
/// their children. It must exceed the per-child stop budget
/// ([`mariner_media::process::DEFAULT_STOP_POLICY`]) so a healthy child
/// normally reaps inside this window instead of being aborted.
pub const DEFAULT_SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// How long an aborted task gets to actually drop its future (and with it any
/// `kill_on_drop` child) before the shutdown proceeds regardless.
const ABORT_SETTLE: Duration = Duration::from_millis(250);

/// What a completed [`ShutdownCoordinator::shutdown`] observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShutdownReport {
    /// Tasks that returned (or panicked) inside the grace window.
    pub finished: usize,
    /// Tasks still running at the deadline that were aborted.
    pub aborted: usize,
    /// Aborted tasks whose future was still not dropped when the settle
    /// window closed. The process is about to exit; the runtime drops them.
    pub abandoned: usize,
}

/// Root shutdown signal + tracked long-lived media tasks. Cheap to clone.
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
    /// `None` only in the instant between reserving the slot and attaching the
    /// spawned handle (the task may finish first). Such a task needs no wait.
    handle: Option<JoinHandle<()>>,
}

/// Removes a task's registry slot when its future completes (normally or by
/// being dropped after an abort), so a long-lived server does not accumulate
/// one entry per HLS session ever served.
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
    /// A fresh coordinator whose token is not cancelled.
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

    /// Whether shutdown has begun (new work must be refused).
    pub fn is_shutting_down(&self) -> bool {
        self.inner.shutting_down.load(Ordering::SeqCst)
    }

    /// Spawn one long-lived media owner and register it for the shutdown wait.
    ///
    /// After shutdown has begun the future is dropped without being spawned:
    /// there is no point starting an HLS session, remux or transcode that the
    /// same shutdown would immediately cancel.
    pub fn spawn<F>(&self, label: impl Into<String>, future: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let label = label.into();
        {
            // Reserve the slot under the same lock `shutdown` drains with, so
            // a spawn that races the start of shutdown is either drained with
            // the rest (and awaited) or refused — never left untracked.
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
                return;
            }
            tasks.insert(
                id,
                TrackedTask {
                    label: label.clone(),
                    handle: None,
                },
            );
        }

        let slot = TaskSlot {
            inner: self.inner.clone(),
            id,
        };
        let handle = tokio::spawn(async move {
            let _slot = slot;
            future.await;
        });

        let mut tasks = self
            .inner
            .tasks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // The task may have already completed and removed its slot; in that
        // case there is nothing to register and the handle is dropped (the
        // task is done, so no work is lost).
        if let Some(task) = tasks.get_mut(&id) {
            task.handle = Some(handle);
        }
    }

    /// Cancel the root token and await every registered task with a hard
    /// bound. Idempotent: a second call is a no-op (the first caller owns the
    /// teardown sequence).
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
                // Finished before its handle was attached — nothing to wait
                // on and no child can still be running.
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
            // for it forever.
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

    /// The child-lifecycle contract end to end: a long-lived task owns a
    /// fake "ffmpeg" (a shell script that sleeps), the root token is
    /// cancelled, and the child is stopped and reaped inside the grace.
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
