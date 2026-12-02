//! R5-5 — a write burst is bounded by backpressure, not by memory growth.
//!
//! The single-writer actor's background lane is a bounded channel: producers
//! await the send. This scenario pushes far more commands than the lane can
//! hold without spawning the actor, proves the producer blocks at a bounded
//! depth (no unbounded queue, no OOM), then starts the actor and proves every
//! command is still accepted. The commands are no-op `ClearMissingBatch`
//! entries so the test measures queue depth, not SQLite throughput.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use mariner_db::write_actor::{WriteActor, WriteCommand};
use sqlx::sqlite::SqliteConnectOptions;
use tokio::sync::oneshot;

use crate::ChaosResult;
use crate::util::ensure;

/// More commands than the low-priority lane can hold (capacity is 8,192).
const TOTAL: usize = 9_000;
/// A hard, capacity-independent ceiling: if the lane accepted more than this
/// before the actor ran, it is not the bounded queue the contract promises.
const MAX_BOUNDED: usize = 16_384;

pub async fn run() -> ChaosResult<()> {
    let tmp = tempfile::tempdir()?;
    let db_path = tmp.path().join("chaos.db");

    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&db_path)
                .create_if_missing(true)
                .pragma("journal_mode", "WAL")
                .pragma("synchronous", "NORMAL"),
        )
        .await?;
    sqlx::migrate!("../../migrations").run(&pool).await?;

    let (actor, handle) = WriteActor::new(&db_path).await?;

    let sent = Arc::new(AtomicUsize::new(0));
    let producer_sent = sent.clone();
    let producer_handle = handle.clone();
    let producer = tokio::spawn(async move {
        for _ in 0..TOTAL {
            let (reply, _reply_rx) = oneshot::channel();
            let command = WriteCommand::ClearMissingBatch {
                item_ids: Vec::new(),
                reply,
            };
            if producer_handle.send_low(command).await.is_err() {
                break;
            }
            producer_sent.fetch_add(1, Ordering::SeqCst);
        }
    });

    // Give the producer ample time to run ahead. With no actor consuming, a
    // bounded lane stops accepting at its capacity.
    tokio::time::sleep(Duration::from_millis(250)).await;
    let queued = sent.load(Ordering::SeqCst);
    ensure(queued > 0, "the writer accepted no commands at all")?;
    ensure(
        queued < TOTAL,
        format!(
            "the writer accepted all {TOTAL} commands without the actor running — the queue is unbounded"
        ),
    )?;
    ensure(
        queued <= MAX_BOUNDED,
        format!("queue depth {queued} exceeds the {MAX_BOUNDED} hard bound"),
    )?;
    // A second window proves the producer is actually blocked (backpressure),
    // not merely slow: the count must not advance while there is no consumer.
    tokio::time::sleep(Duration::from_millis(250)).await;
    let still_queued = sent.load(Ordering::SeqCst);
    ensure(
        still_queued == queued,
        format!(
            "producer advanced from {queued} to {still_queued} without an actor — the send is not blocking"
        ),
    )?;

    // Start the actor: the blocked send must resume and the producer finish.
    let actor_task = actor.spawn();
    tokio::time::timeout(Duration::from_secs(20), producer)
        .await
        .map_err(|_| {
            crate::ChaosError::Contract(
                "the producer stayed blocked after the actor started".into(),
            )
        })??;
    ensure(
        sent.load(Ordering::SeqCst) == TOTAL,
        format!(
            "only {} of {TOTAL} commands were accepted after the actor drained",
            sent.load(Ordering::SeqCst)
        ),
    )?;

    handle.shutdown();
    tokio::time::timeout(Duration::from_secs(20), actor_task)
        .await
        .map_err(|_| crate::ChaosError::Contract("the write actor did not stop".into()))??;
    pool.close().await;
    Ok(())
}
