use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use mariner_core::event_subscribers::ActivityFeedSubscriber;
use mariner_core::events::{BackupRestored, EventBus};
use mariner_core::services::{ActivityFeedService, ExecutorRegistry, QueueService};
use mariner_core::shutdown::ShutdownCoordinator;
use mariner_core::{BackupId, SqlValue, TableName, WriteActorHandle, WritePriority, boot};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
struct TestState {
    writer: WriteActorHandle,
    entered: tokio::sync::mpsc::UnboundedSender<()>,
}

async fn slow_write(State(state): State<TestState>) -> Result<StatusCode, (StatusCode, String)> {
    let _ = state.entered.send(());
    // Keep the request in flight long enough for shutdown to begin while the
    // writer is still serving this request.
    tokio::time::sleep(Duration::from_millis(150)).await;
    state
        .writer
        .insert(
            WritePriority::High,
            TableName::AppSettings,
            vec!["key", "value", "updated_at"],
            vec![
                SqlValue::text("test.shutdown_write"),
                SqlValue::text("\"committed\""),
                SqlValue::integer(1),
            ],
        )
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(StatusCode::OK)
}

#[tokio::test]
async fn graceful_shutdown_drains_in_flight_write_and_checkpoints_both_wals() {
    let dir = tempfile::tempdir().expect("tempdir");
    let main_path = dir.path().join("mariner.db");
    let events_path = dir.path().join("events.db");

    let main_pool = boot::init_pool_with(&main_path, &boot::PoolConfig::default())
        .await
        .expect("main pool");
    let events_pool = boot::init_event_pool_with(&events_path, &boot::PoolConfig::default())
        .await
        .expect("events pool");

    let (writer_actor, writer_handle) = boot::WriteActor::new(&main_path).await.expect("writer");
    let writer_task = writer_actor.spawn();

    let activity_service = ActivityFeedService::new(events_pool.clone());
    let activity_feed = ActivityFeedSubscriber::new(activity_service);
    let mut bus = EventBus::new();
    bus.subscribe(activity_feed.clone());
    bus.publish(&BackupRestored {
        backup_id: BackupId::new().to_string(),
    })
    .await;

    let queue = QueueService::new(main_pool.clone(), ExecutorRegistry::new());
    let media = ShutdownCoordinator::new();

    let (entered_tx, mut entered_rx) = tokio::sync::mpsc::unbounded_channel();
    let test_state = TestState {
        writer: writer_handle.clone(),
        entered: entered_tx,
    };
    let router = Router::new()
        .route("/write", post(slow_write))
        .with_state(test_state);

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let shutdown = CancellationToken::new();
    let (signal_tx, signal_rx) = tokio::sync::oneshot::channel::<()>();
    let serve_task = tokio::spawn(mariner::lifecycle::serve_until_signal(
        listener,
        router,
        shutdown.clone(),
        async move {
            let _ = signal_rx.await;
        },
    ));

    let mut stream = TcpStream::connect(addr).await.expect("connect");
    stream
        .write_all(
            b"POST /write HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await
        .expect("write request");

    tokio::time::timeout(Duration::from_secs(2), entered_rx.recv())
        .await
        .expect("request should reach handler")
        .expect("entered signal");

    // Shutdown begins while the handler is still in flight.
    signal_tx.send(()).expect("signal shutdown");
    let _ = shutdown.cancelled().await;

    let mut response = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut response))
        .await
        .expect("in-flight response must complete during drain")
        .expect("read response");
    let response = String::from_utf8_lossy(&response);
    assert!(
        response.starts_with("HTTP/1.1 200"),
        "in-flight write should succeed, got: {response}"
    );

    tokio::time::timeout(Duration::from_secs(3), serve_task)
        .await
        .expect("server should exit after drain")
        .expect("serve task")
        .expect("serve result");

    // Wait until the writer is still serving (teardown happens after drain).
    let health = writer_handle.health();
    assert!(
        health.is_healthy(),
        "writer must not stop before HTTP drains"
    );

    // Teardown itself must cancel token-observing loops even if the caller
    // reaches it through an early server error with an uncancelled token.
    let teardown_token = CancellationToken::new();
    let loop_token = teardown_token.clone();
    let background_task = tokio::spawn(async move {
        loop_token.cancelled().await;
    });
    mariner::lifecycle::graceful_teardown(mariner::lifecycle::TeardownResources {
        shutdown: teardown_token,
        queue,
        media,
        background_tasks: vec![background_task],
        activity_feed,
        writer: writer_handle.clone(),
        writer_task,
        main_pool: main_pool.clone(),
        events_pool: events_pool.clone(),
    })
    .await;

    let stored: String =
        sqlx::query_scalar("SELECT value FROM app_settings WHERE key = 'test.shutdown_write'")
            .fetch_one(&main_pool)
            .await
            .expect("in-flight write persisted");
    assert_eq!(stored, "\"committed\"");

    let activity_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM activity_feed")
        .fetch_one(&events_pool)
        .await
        .expect("events row count");
    assert_eq!(activity_count, 1, "queued activity event must be drained");

    // Both WAL files should be empty after the verified TRUNCATE checkpoints.
    for path in [&main_path, &events_path] {
        let wal = path.with_extension("db-wal");
        if let Ok(meta) = std::fs::metadata(&wal) {
            assert_eq!(meta.len(), 0, "WAL {} should be truncated", wal.display());
        }
    }
}
