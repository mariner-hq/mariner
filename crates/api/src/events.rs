//! Domain-event subscriber wiring.
//!
//! [`LoggingSubscriber`] logs each published event with event-specific fields;
//! other consumers are separate subscribers.

use async_trait::async_trait;
use mariner_core::events::{
    BulkEnrichmentProgress, DomainEvent, DownloadUpdated, EventSubscriber, ItemMetadataUpdated,
    JobUpdated, LibraryScanned, ProbeBatchProgress, ScanCancelled, StreamStarted,
    TrickplayBatchProgress, TrickplayFailed, TrickplayGenerated,
};

/// Logs every domain event with structured, event-specific fields.
///
/// Level policy: state facts (scan completed, metadata updated, stream
/// started) log at info. Periodic progress ticks log at debug, except the
/// final tick (`done == total`), which is promoted to info so a run's
/// completion is always visible at the default level.
pub struct LoggingSubscriber;

#[async_trait]
impl EventSubscriber for LoggingSubscriber {
    fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
        true
    }

    async fn handle(&self, event: &dyn DomainEvent) {
        // Downcast to each known type. The linear chain is deliberate while the
        // event catalog is small; unknown events fall back to a Debug dump.
        if let Some(e) = event.as_any().downcast_ref::<LibraryScanned>() {
            log_library_scanned(e);
            return;
        }
        if let Some(e) = event.as_any().downcast_ref::<ItemMetadataUpdated>() {
            tracing::info!(
                event = ItemMetadataUpdated::EVENT_NAME,
                item_id = %e.item_id,
                provider = %e.provider,
                "metadata updated"
            );
            return;
        }
        if let Some(e) = event.as_any().downcast_ref::<StreamStarted>() {
            tracing::info!(
                event = StreamStarted::EVENT_NAME,
                user_id = %e.user_id,
                item_id = %e.item_id,
                position_seconds = %e.position_seconds,
                "stream started"
            );
            return;
        }
        if let Some(e) = event.as_any().downcast_ref::<BulkEnrichmentProgress>() {
            log_bulk_enrichment_progress(e);
            return;
        }
        if let Some(e) = event.as_any().downcast_ref::<ProbeBatchProgress>() {
            log_probe_progress(e);
            return;
        }
        if let Some(e) = event.as_any().downcast_ref::<ScanCancelled>() {
            tracing::info!(
                event = ScanCancelled::EVENT_NAME,
                library_id = %e.library_id,
                "scan cancelled"
            );
            return;
        }
        if let Some(e) = event.as_any().downcast_ref::<TrickplayGenerated>() {
            tracing::info!(
                event = TrickplayGenerated::EVENT_NAME,
                item_id = %e.item_id,
                library_id = %e.library_id,
                frame_count = e.frame_count,
                elapsed_ms = e.elapsed_ms,
                hwaccel = e.hwaccel_used,
                "trickplay sprite generated"
            );
            return;
        }
        if let Some(e) = event.as_any().downcast_ref::<TrickplayFailed>() {
            tracing::warn!(
                event = TrickplayFailed::EVENT_NAME,
                item_id = %e.item_id,
                library_id = %e.library_id,
                reason = %e.reason,
                "trickplay sprite generation failed"
            );
            return;
        }
        if let Some(e) = event.as_any().downcast_ref::<TrickplayBatchProgress>() {
            log_trickplay_batch_progress(e);
            return;
        }
        if let Some(e) = event.as_any().downcast_ref::<DownloadUpdated>() {
            if mariner_core::events::is_transient(event) {
                tracing::debug!(
                    event = DownloadUpdated::EVENT_NAME,
                    download_id = %e.download_id,
                    status = %e.status,
                    progress = ?e.progress,
                    "download progress"
                );
            } else {
                tracing::info!(
                    event = DownloadUpdated::EVENT_NAME,
                    download_id = %e.download_id,
                    status = %e.status,
                    file_size = ?e.file_size,
                    error = ?e.error,
                    "download updated"
                );
            }
            return;
        }
        if let Some(e) = event.as_any().downcast_ref::<JobUpdated>() {
            if mariner_core::events::is_transient(event) {
                tracing::debug!(
                    event = JobUpdated::EVENT_NAME,
                    job_id = %e.job_id,
                    kind = %e.kind,
                    status = e.status.as_str(),
                    progress = ?e.progress,
                    "job progress"
                );
            } else {
                tracing::info!(
                    event = JobUpdated::EVENT_NAME,
                    job_id = %e.job_id,
                    kind = %e.kind,
                    status = e.status.as_str(),
                    attempts = e.attempts,
                    interruptions = e.interruptions,
                    "job updated"
                );
            }
            return;
        }
        tracing::info!(event = event.event_name(), ?event, "domain event");
    }
}

/// Log a completed library scan with the full report, plus a warn per issue.
fn log_library_scanned(e: &LibraryScanned) {
    tracing::info!(
        event = LibraryScanned::EVENT_NAME,
        library_id = %e.library_id,
        files_found = e.report.files_found,
        files_inserted = e.report.files_inserted,
        files_updated = e.report.files_updated,
        files_skipped = e.report.files_skipped,
        files_marked_missing = e.report.files_marked_missing,
        files_reappeared = e.report.files_reappeared,
        files_relinked = e.report.files_relinked,
        issues = e.report.issues.len(),
        "library scanned"
    );
    for issue in &e.report.issues {
        tracing::warn!(
            event = LibraryScanned::EVENT_NAME,
            library_id = %e.library_id,
            ?issue,
            "scan issue"
        );
    }
}

/// Log bulk enrichment progress: debug ticks, info on the final tick.
fn log_bulk_enrichment_progress(e: &BulkEnrichmentProgress) {
    // Only `run_complete` marks a real finish: item counters can reach done ==
    // total while show tasks still run, so `done >= total` alone would log
    // "finished" on every intermediate tick.
    if e.run_complete {
        tracing::info!(
            event = BulkEnrichmentProgress::EVENT_NAME,
            library_id = %e.library_id,
            done = e.done,
            total = e.total,
            enriched = e.enriched,
            skipped = e.skipped,
            failed = e.failed,
            episodes_written = e.episodes_written,
            shows_done = e.shows_done,
            shows_failed = e.shows_failed,
            run_complete = e.run_complete,
            "bulk enrichment finished"
        );
    } else {
        tracing::debug!(
            event = BulkEnrichmentProgress::EVENT_NAME,
            library_id = %e.library_id,
            done = e.done,
            total = e.total,
            enriched = e.enriched,
            skipped = e.skipped,
            failed = e.failed,
            episodes_written = e.episodes_written,
            shows_done = e.shows_done,
            shows_failed = e.shows_failed,
            "enrichment progress"
        );
    }
}

/// Log probe batch progress: debug ticks, info on the terminal tick only.
fn log_probe_progress(e: &ProbeBatchProgress) {
    if e.run_complete {
        tracing::info!(
            event = ProbeBatchProgress::EVENT_NAME,
            library_id = %e.library_id,
            done = e.done,
            total = e.total,
            probed = e.probed,
            already_fresh = e.already_fresh,
            failed = e.failed,
            "probe batch finished"
        );
    } else {
        tracing::debug!(
            event = ProbeBatchProgress::EVENT_NAME,
            library_id = %e.library_id,
            done = e.done,
            total = e.total,
            probed = e.probed,
            already_fresh = e.already_fresh,
            failed = e.failed,
            "probe progress"
        );
    }
}

/// Log trickplay batch progress: debug ticks, info on the final tick.
fn log_trickplay_batch_progress(e: &TrickplayBatchProgress) {
    if e.done >= e.total {
        tracing::info!(
            event = TrickplayBatchProgress::EVENT_NAME,
            library_id = %e.library_id,
            done = e.done,
            total = e.total,
            generated = e.generated,
            already_fresh = e.already_fresh,
            failed = e.failed,
            "trickplay batch finished"
        );
    } else {
        tracing::debug!(
            event = TrickplayBatchProgress::EVENT_NAME,
            library_id = %e.library_id,
            done = e.done,
            total = e.total,
            generated = e.generated,
            already_fresh = e.already_fresh,
            failed = e.failed,
            "trickplay progress"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mariner_core::events::EventBus;
    use mariner_core::scanner::{ScanIssue, ScanReport};
    use mariner_core::{ItemId, LibraryId, UserId};
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    /// A `MakeWriter` that appends formatted log output to a shared buffer so
    /// tests can assert on what the subscriber actually emitted.
    #[derive(Clone)]
    struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CaptureWriter {
        type Writer = CaptureGuard;

        fn make_writer(&'a self) -> Self::Writer {
            CaptureGuard(self.0.clone())
        }
    }

    struct CaptureGuard(Arc<Mutex<Vec<u8>>>);

    impl Write for CaptureGuard {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Installs a fmt subscriber that captures formatted output into a buffer
    /// at `max_level`, returning the capture. The subscriber is thread-local
    /// (`set_default`), so tests run on a `current_thread` runtime to avoid
    /// other tests' events landing in the buffer.
    struct Capture {
        buffer: Arc<Mutex<Vec<u8>>>,
        _guard: tracing::subscriber::DefaultGuard,
    }

    impl Capture {
        fn install(max_level: tracing::Level) -> Self {
            let buffer: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
            let subscriber = tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(CaptureWriter(buffer.clone()))
                .with_max_level(max_level)
                .finish();
            let _guard = tracing::subscriber::set_default(subscriber);
            Self { buffer, _guard }
        }

        fn output(&self) -> String {
            String::from_utf8(self.buffer.lock().unwrap().clone()).unwrap()
        }
    }

    fn scanned_event() -> LibraryScanned {
        LibraryScanned {
            library_id: LibraryId::parse_str("11111111-1111-4111-8111-111111111111").unwrap(),
            report: ScanReport {
                files_found: 5,
                files_inserted: 3,
                files_skipped: 1,
                files_updated: 1,
                files_marked_missing: 0,
                files_reappeared: 0,
                files_relinked: 0,
                issues: Vec::new(),
            },
        }
    }

    fn bus_with_logging_subscriber() -> EventBus {
        let mut bus = EventBus::new();
        bus.subscribe(LoggingSubscriber);
        bus
    }

    #[tokio::test(flavor = "current_thread")]
    async fn library_scanned_logs_structured_fields() {
        let cap = Capture::install(tracing::Level::INFO);
        bus_with_logging_subscriber()
            .publish(&scanned_event())
            .await;

        let out = cap.output();
        assert!(out.contains("library scanned"), "missing scan log: {out}");
        assert!(
            out.contains("library_id=11111111-1111-4111-8111-111111111111"),
            "missing library id: {out}"
        );
        assert!(out.contains("files_found=5"), "missing files_found: {out}");
        assert!(
            out.contains("files_inserted=3"),
            "missing files_inserted: {out}"
        );
        assert!(
            out.contains("files_skipped=1"),
            "missing files_skipped: {out}"
        );
        assert!(out.contains("issues=0"), "missing issues count: {out}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn library_scanned_issues_log_warns_per_issue() {
        let cap = Capture::install(tracing::Level::INFO);
        let mut event = scanned_event();
        event.report.issues.push(ScanIssue {
            path: "/mnt/broken.mkv".to_owned(),
            message: "permission denied".to_owned(),
        });
        bus_with_logging_subscriber().publish(&event).await;

        let out = cap.output();
        assert!(out.contains("issues=1"), "missing issues count: {out}");
        assert!(out.contains("WARN"), "scan issue should log at warn: {out}");
        assert!(out.contains("scan issue"), "missing issue log: {out}");
        assert!(
            out.contains("permission denied"),
            "issue detail should be present: {out}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn item_metadata_updated_logs_fields() {
        let cap = Capture::install(tracing::Level::INFO);
        bus_with_logging_subscriber()
            .publish(&ItemMetadataUpdated {
                item_id: ItemId::parse_str("22222222-2222-4222-8222-222222222222").unwrap(),
                provider: "tmdb".to_owned(),
            })
            .await;

        let out = cap.output();
        assert!(out.contains("metadata updated"), "missing log: {out}");
        assert!(
            out.contains("item_id=22222222-2222-4222-8222-222222222222"),
            "missing item id: {out}"
        );
        assert!(out.contains("provider=tmdb"), "missing provider: {out}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn stream_started_logs_fields() {
        let cap = Capture::install(tracing::Level::INFO);
        bus_with_logging_subscriber()
            .publish(&StreamStarted {
                user_id: UserId::parse_str("33333333-3333-4333-8333-333333333333").unwrap(),
                item_id: ItemId::parse_str("44444444-4444-4444-8444-444444444444").unwrap(),
                position_seconds: 0.0,
            })
            .await;

        let out = cap.output();
        assert!(out.contains("stream started"), "missing log: {out}");
        assert!(
            out.contains("user_id=33333333-3333-4333-8333-333333333333"),
            "missing user id: {out}"
        );
        assert!(
            out.contains("item_id=44444444-4444-4444-8444-444444444444"),
            "missing item id: {out}"
        );
        assert!(
            out.contains("position_seconds=0"),
            "missing position_seconds: {out}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn enrichment_progress_intermediate_ticks_are_debug_final_is_info() {
        let cap = Capture::install(tracing::Level::INFO);
        let bus = bus_with_logging_subscriber();

        bus.publish(&BulkEnrichmentProgress {
            library_id: LibraryId::parse_str("55555555-5555-4555-8555-555555555555").unwrap(),
            done: 1,
            total: 5,
            enriched: 1,
            skipped: 0,
            failed: 0,
            episodes_written: 0,
            shows_done: 0,
            shows_failed: 0,
            failed_paths: vec![],
            run_complete: false,
        })
        .await;
        assert!(
            !cap.output().contains("enrichment progress"),
            "intermediate tick should not log at info"
        );

        bus.publish(&BulkEnrichmentProgress {
            library_id: LibraryId::parse_str("55555555-5555-4555-8555-555555555555").unwrap(),
            done: 5,
            total: 5,
            enriched: 4,
            skipped: 0,
            failed: 1,
            episodes_written: 0,
            shows_done: 0,
            shows_failed: 0,
            failed_paths: vec![],
            run_complete: true,
        })
        .await;
        let out = cap.output();
        assert!(
            out.contains("bulk enrichment finished"),
            "missing final log: {out}"
        );
        assert!(out.contains("done=5"), "missing done: {out}");
        assert!(out.contains("enriched=4"), "missing enriched: {out}");
        assert!(out.contains("failed=1"), "missing failed: {out}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn enrichment_progress_intermediate_tick_visible_at_debug() {
        let cap = Capture::install(tracing::Level::DEBUG);
        bus_with_logging_subscriber()
            .publish(&BulkEnrichmentProgress {
                library_id: LibraryId::parse_str("55555555-5555-4555-8555-555555555555").unwrap(),
                done: 1,
                total: 5,
                enriched: 1,
                skipped: 0,
                failed: 0,
                episodes_written: 0,
                shows_done: 0,
                shows_failed: 0,
                failed_paths: vec![],
                run_complete: false,
            })
            .await;

        let out = cap.output();
        assert!(out.contains("enrichment progress"), "missing tick: {out}");
    }

    /// A TV run's item counters reach done == total while show tasks are still
    /// running — those intermediate ticks must NOT log "bulk enrichment
    /// finished" at INFO (only the run_complete event may).
    #[tokio::test(flavor = "current_thread")]
    async fn enrichment_progress_done_equals_total_but_run_incomplete_stays_debug() {
        let cap = Capture::install(tracing::Level::INFO);
        bus_with_logging_subscriber()
            .publish(&BulkEnrichmentProgress {
                library_id: LibraryId::parse_str("55555555-5555-4555-8555-555555555555").unwrap(),
                done: 345,
                total: 345,
                enriched: 0,
                skipped: 0,
                failed: 345,
                episodes_written: 2900,
                shows_done: 0,
                shows_failed: 0,
                failed_paths: vec![],
                run_complete: false,
            })
            .await;

        let out = cap.output();
        assert!(
            !out.contains("bulk enrichment finished"),
            "intermediate tick with done==total must not log 'finished': {out}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn probe_progress_final_tick_logs_at_info() {
        let cap = Capture::install(tracing::Level::INFO);
        bus_with_logging_subscriber()
            .publish(&ProbeBatchProgress {
                library_id: LibraryId::parse_str("55555555-5555-4555-8555-555555555555").unwrap(),
                done: 3,
                total: 3,
                probed: 2,
                already_fresh: 0,
                failed: 1,
                run_complete: true,
            })
            .await;

        let out = cap.output();
        assert!(
            out.contains("probe batch finished"),
            "missing final log: {out}"
        );
        assert!(out.contains("probed=2"), "missing probed: {out}");
        assert!(out.contains("failed=1"), "missing failed: {out}");
    }

    /// A probe tick with `done == total` that is not the terminal event must
    /// stay at debug; only the `run_complete` tick marks the run finished.
    #[tokio::test(flavor = "current_thread")]
    async fn probe_progress_done_equals_total_but_run_incomplete_stays_debug() {
        let cap = Capture::install(tracing::Level::INFO);
        bus_with_logging_subscriber()
            .publish(&ProbeBatchProgress {
                library_id: LibraryId::parse_str("55555555-5555-4555-8555-555555555555").unwrap(),
                done: 3,
                total: 3,
                probed: 2,
                already_fresh: 0,
                failed: 1,
                run_complete: false,
            })
            .await;

        let out = cap.output();
        assert!(
            !out.contains("probe batch finished"),
            "done==total without run_complete must not log finished: {out}"
        );
    }

    /// A future, unknown event type — the subscriber must fall back to the
    /// generic Debug dump rather than silently dropping it.
    #[derive(Debug)]
    struct MysteryEvent;

    impl DomainEvent for MysteryEvent {
        fn event_name(&self) -> &'static str {
            "mystery.event"
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unknown_event_falls_back_to_generic_log() {
        let cap = Capture::install(tracing::Level::INFO);
        bus_with_logging_subscriber().publish(&MysteryEvent).await;

        let out = cap.output();
        assert!(out.contains("domain event"), "missing generic log: {out}");
        assert!(out.contains("mystery.event"), "missing event name: {out}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn trickplay_generated_logs_structured_fields() {
        let cap = Capture::install(tracing::Level::INFO);
        bus_with_logging_subscriber()
            .publish(&TrickplayGenerated {
                item_id: ItemId::parse_str("11111111-1111-4111-8111-111111111111").unwrap(),
                library_id: LibraryId::parse_str("22222222-2222-4222-8222-222222222222").unwrap(),
                frame_count: 120,
                elapsed_ms: 3400,
                hwaccel_used: false,
            })
            .await;

        let out = cap.output();
        assert!(
            out.contains("trickplay sprite generated"),
            "missing log: {out}"
        );
        assert!(
            out.contains("item_id=11111111-1111-4111-8111-111111111111"),
            "missing item id: {out}"
        );
        assert!(
            out.contains("library_id=22222222-2222-4222-8222-222222222222"),
            "missing library id: {out}"
        );
        assert!(
            out.contains("frame_count=120"),
            "missing frame_count: {out}"
        );
        assert!(out.contains("elapsed_ms=3400"), "missing elapsed_ms: {out}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn trickplay_failed_logs_at_warn() {
        let cap = Capture::install(tracing::Level::WARN);
        bus_with_logging_subscriber()
            .publish(&TrickplayFailed {
                item_id: ItemId::parse_str("11111111-1111-4111-8111-111111111111").unwrap(),
                library_id: LibraryId::parse_str("22222222-2222-4222-8222-222222222222").unwrap(),
                reason: "ffmpeg exited with code 1".to_owned(),
            })
            .await;

        let out = cap.output();
        assert!(
            out.contains("trickplay sprite generation failed"),
            "missing log: {out}"
        );
        assert!(out.contains("WARN"), "should log at warn: {out}");
        assert!(
            out.contains("ffmpeg exited with code 1"),
            "missing reason: {out}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn trickplay_batch_progress_final_tick_logs_at_info() {
        let cap = Capture::install(tracing::Level::INFO);
        bus_with_logging_subscriber()
            .publish(&TrickplayBatchProgress {
                library_id: LibraryId::parse_str("55555555-5555-4555-8555-555555555555").unwrap(),
                done: 10,
                total: 10,
                generated: 9,
                already_fresh: 0,
                failed: 1,
            })
            .await;

        let out = cap.output();
        assert!(
            out.contains("trickplay batch finished"),
            "missing final log: {out}"
        );
        assert!(out.contains("generated=9"), "missing generated: {out}");
        assert!(out.contains("failed=1"), "missing failed: {out}");
    }
}
