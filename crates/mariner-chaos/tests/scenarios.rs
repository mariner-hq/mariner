//! Assertion suite for the chaos scenarios.
//!
//! Every test is `#[ignore]`d: the harness is a scheduled or manual tool, not a
//! blocking gate. Run them with `bash scripts/chaos.sh`, which adds
//! `--ignored --test-threads=1`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use mariner_chaos::scenarios;

const HINT: &str = "chaos scenario failed; see docs/chaos.md";

#[ignore = "chaos harness (manual/scheduled): bash scripts/chaos.sh"]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_sigterm_reaps_child() {
    scenarios::shutdown_sigterm::run().await.expect(HINT);
}

#[ignore = "chaos harness (manual/scheduled): bash scripts/chaos.sh"]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fake_ffmpeg_sigkill_tombstone() {
    scenarios::fake_ffmpeg_sigkill::run().await.expect(HINT);
}

#[ignore = "chaos harness (manual/scheduled): bash scripts/chaos.sh"]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn source_unlink_mid_session() {
    scenarios::source_unlink::run().await.expect(HINT);
}

#[ignore = "chaos harness (manual/scheduled): bash scripts/chaos.sh"]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stalled_reader_isolated() {
    scenarios::stalled_reader::run().await.expect(HINT);
}

#[ignore = "chaos harness (manual/scheduled): bash scripts/chaos.sh"]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn db_write_burst_backpressure() {
    scenarios::db_write_burst::run().await.expect(HINT);
}

#[ignore = "chaos harness (manual/scheduled): bash scripts/chaos.sh"]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_reader_lifecycle() {
    scenarios::direct_reader::run().await.expect(HINT);
}

#[ignore = "chaos harness (manual/scheduled): bash scripts/chaos.sh"]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn twenty_disconnects_no_leak() {
    scenarios::disconnect_burst::run().await.expect(HINT);
}
