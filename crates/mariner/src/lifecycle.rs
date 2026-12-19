//! HTTP listener lifecycle with a drain-first graceful shutdown.

use std::future::Future;
use std::net::SocketAddr;

use axum::Router;
use mariner_core::WriteActorHandle;
use mariner_core::event_subscribers::ActivityFeedSubscriber;
use mariner_core::services::QueueService;
use mariner_core::shutdown::ShutdownCoordinator;
use sqlx::SqlitePool;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Serve `router` on `listener` until `signal` resolves. On signal, cancel the
/// shared shutdown token (which stops long-lived streams), stop accepting new
/// connections, and wait for in-flight connections to drain before returning.
/// Teardown of services runs only after this future returns.
pub async fn serve_until_signal<F>(
    listener: TcpListener,
    router: Router,
    shutdown: CancellationToken,
    signal: F,
) -> std::io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let signal_shutdown = shutdown.clone();
    let result = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        signal.await;
        signal_shutdown.cancel();
    })
    .await;
    // Early server errors must still cancel background loops and streaming
    // bodies before the caller starts teardown.
    shutdown.cancel();
    result
}

/// Everything needed for post-drain teardown, grouped to keep the call site
/// readable and the ownership obvious.
pub struct TeardownResources {
    pub shutdown: CancellationToken,
    pub queue: QueueService,
    pub media: ShutdownCoordinator,
    pub background_tasks: Vec<JoinHandle<()>>,
    pub activity_feed: ActivityFeedSubscriber,
    pub writer: WriteActorHandle,
    pub writer_task: JoinHandle<()>,
    pub main_pool: SqlitePool,
    pub events_pool: SqlitePool,
}

/// Post-drain teardown: stop queue/media, await background ticks, drain the
/// activity-feed worker, fully drain the writer, then verify-checkpoint both
/// databases. Called only after `serve_until_signal` returns.
pub async fn graceful_teardown(resources: TeardownResources) {
    let TeardownResources {
        shutdown,
        queue,
        media,
        background_tasks,
        activity_feed,
        writer,
        writer_task,
        main_pool,
        events_pool,
    } = resources;

    // Defensive: any server exit path cancels before we join token-observing
    // background loops.
    shutdown.cancel();

    queue.shutdown().await;
    let report = media
        .shutdown(mariner_core::shutdown::DEFAULT_SHUTDOWN_GRACE)
        .await;
    tracing::info!(
        finished = report.finished,
        aborted = report.aborted,
        abandoned = report.abandoned,
        "media children stopped"
    );
    for task in background_tasks {
        let _ = task.await;
    }
    activity_feed.shutdown().await;

    writer.shutdown();
    if let Err(e) = writer_task.await {
        tracing::error!(error = %e, "write actor task ended with an error");
    }
    if let Err(e) = mariner_core::boot::checkpoint_wal(&main_pool).await {
        tracing::warn!(error = %e, "shutdown main WAL checkpoint failed");
    }
    if let Err(e) = mariner_core::boot::checkpoint_wal(&events_pool).await {
        tracing::warn!(error = %e, "shutdown events WAL checkpoint failed");
    }
}
