//! In-process domain events.
//!
//! Business actions emit *facts that already happened* ([`DomainEvent`]) onto
//! the [`EventBus`] instead of directly coordinating unrelated concerns. This
//! keeps use cases focused while letting new behaviors (search indexing,
//! cache refresh, WebSocket notifications, metrics, audit logging) be added as
//! subscribers without modifying the business logic that published the event.
//!
//! The bus is strictly in-process: subscribers run sequentially on the
//! publisher's task, in registration order. A subscriber that fails is
//! responsible for containing its own error — a logging subscriber must not
//! break the scan that published the event.

use crate::scanner::ScanReport;
use crate::{
    DownloadId, ItemId, JobId, JobStatus, LibraryId, PartyId, ProgressUnit, UserId, WaitingReason,
};
use async_trait::async_trait;
use std::any::Any;
use std::fmt::Debug;
use std::sync::Arc;

#[cfg(test)]
use std::sync::Mutex;

/// Who may receive an event on a viewer-scoped stream.
///
/// This is the server-side authorization boundary for realtime delivery: a
/// transport must filter every event against the connection's viewer before
/// sending it. The default is deliberately the narrowest audience, so a new
/// event cannot become visible to non-admins by accident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventAudience {
    /// Admin-only (the default for every new domain event).
    Admin,
    /// Any authenticated user.
    Authenticated,
    /// Exactly one user.
    User(UserId),
    /// A party room channel. Never valid on the global viewer stream; the
    /// party route owns its own membership gate.
    Party(PartyId),
}

/// One serialized event ready for a realtime transport.
///
/// The name rides alongside the already-serialized payload so a transport
/// never has to re-parse the JSON to route it. The audience is the delivery
/// contract: transports filter on it and never trust the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventEnvelope {
    pub name: String,
    pub audience: EventAudience,
    pub payload: String,
}

impl EventEnvelope {
    pub fn new(
        name: impl Into<String>,
        audience: EventAudience,
        payload: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            audience,
            payload: payload.into(),
        }
    }

    /// Whether this envelope may be delivered on a viewer-scoped connection.
    pub fn visible_to(&self, user_id: &UserId, is_admin: bool) -> bool {
        match &self.audience {
            EventAudience::Admin => is_admin,
            EventAudience::Authenticated => true,
            EventAudience::User(recipient) => recipient == user_id,
            // Party events travel only on their per-room channel.
            EventAudience::Party(_) => false,
        }
    }
}

/// A domain event — something that already happened, not a command.
pub trait DomainEvent: Any + Debug + Send + Sync + 'static {
    /// Stable name for the event type. Subscribers use it in `interested_in`.
    fn event_name(&self) -> &'static str;

    /// Who may receive this event on a viewer-scoped realtime stream.
    ///
    /// Defaults to [`EventAudience::Admin`] (deny by default).
    fn audience(&self) -> EventAudience {
        EventAudience::Admin
    }

    /// Downcast support for subscribers that need the concrete event type.
    fn as_any(&self) -> &dyn Any;
}

/// A subscriber registered on the bus.
///
/// `handle` runs on the publisher's task via [`EventBus::publish`]; it must be
/// `Send` (enforced via `async-trait`, matching the metadata providers).
#[async_trait]
pub trait EventSubscriber: Send + Sync + 'static {
    /// Whether this subscriber wants to handle the given event.
    fn interested_in(&self, event: &dyn DomainEvent) -> bool;

    /// Handle the event. Called only when [`interested_in`](Self::interested_in)
    /// returned `true`.
    async fn handle(&self, event: &dyn DomainEvent);
}

/// In-process event bus. Subscribers are matched per event by
/// [`EventSubscriber::interested_in`].
///
/// Cheap to clone (subscribers are shared via `Arc`) so the bus can be owned
/// by `AppState`, the scanner, and any other publisher that needs it.
#[derive(Clone, Default)]
pub struct EventBus {
    subscribers: Vec<Arc<dyn EventSubscriber>>,
}

impl EventBus {
    /// Create an empty bus. Subscribers are registered with [`subscribe`](Self::subscribe).
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a subscriber. It starts receiving matching events immediately.
    pub fn subscribe(&mut self, subscriber: impl EventSubscriber) {
        self.subscribers.push(Arc::new(subscriber));
    }

    /// Publish an event to every interested subscriber, in registration order.
    pub async fn publish(&self, event: &dyn DomainEvent) {
        for subscriber in &self.subscribers {
            if subscriber.interested_in(event) {
                subscriber.handle(event).await;
            }
        }
    }

    /// Number of registered subscribers (used by wiring tests).
    pub fn subscriber_count(&self) -> usize {
        self.subscribers.len()
    }
}

/// Emitted after a library scan completes.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LibraryScanned {
    /// The library that was scanned.
    pub library_id: LibraryId,
    /// The scan summary (inserts, updates, missing files, …).
    pub report: ScanReport,
}

impl LibraryScanned {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "library.scanned";
}

impl DomainEvent for LibraryScanned {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted when an admin changes a runtime setting.
///
/// Payload-minimal on purpose: only the changed setting's `{key, value}` —
/// the shared bus (SSE, webhooks, activity feed) must not leak anything else.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SettingsUpdated {
    pub key: String,
    pub value: serde_json::Value,
}

impl SettingsUpdated {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "settings.updated";
}

impl DomainEvent for SettingsUpdated {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted when an admin revokes a session.
///
/// Deliberately carries no token and no user id — revoking by token is the
/// point, and the public SSE stream must not leak who was revoked.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SessionRevoked {}

impl SessionRevoked {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "session.revoked";
}

impl DomainEvent for SessionRevoked {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted when a database backup is created.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BackupCreated {
    pub backup_id: String,
    pub size_bytes: i64,
}

impl BackupCreated {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "backup.created";
}

impl DomainEvent for BackupCreated {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted after a pending restore is applied at boot.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BackupRestored {
    pub backup_id: String,
}

impl BackupRestored {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "backup.restored";
}

impl DomainEvent for BackupRestored {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted when a library's scan schedule changes.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanScheduleUpdated {
    pub library_id: String,
}

impl ScanScheduleUpdated {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "scan_schedule.updated";
}

impl DomainEvent for ScanScheduleUpdated {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted when a scheduled task is created, edited, or deleted via the admin
/// API. Payload-minimal (no scope details) so it is safe on the public stream.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScheduledTaskUpdated {
    pub task_id: String,
}

impl ScheduledTaskUpdated {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "scheduled_task.updated";
}

impl DomainEvent for ScheduledTaskUpdated {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted when a download's state or numeric progress changes.
///
/// Delivered to exactly one viewer ([`EventAudience::User`] of the row's
/// owner) — a download belongs to one account, so it must never ride the
/// admin or authenticated-wide audience. The payload describes only that
/// account's row: no media path, title, or other account's identity.
///
/// A row removed by retention, expiry, eviction or an explicit delete
/// publishes `cancelled` (the terminal vocabulary has no `removed`); the
/// client refetches the authoritative list to confirm the row is gone.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct DownloadUpdated {
    /// The delivery recipient. Never serialized: the payload must not carry
    /// an account identity, and the transport routes on the envelope audience.
    #[serde(skip)]
    pub owner: UserId,
    /// The download row that changed.
    pub download_id: DownloadId,
    /// The download status vocabulary: `queued` | `waiting` | `preparing` |
    /// `ready` | `failed` | `cancelled`.
    pub status: String,
    /// Last persisted progress snapshot, when the preparation has reported any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<DownloadProgress>,
    /// `playback_active` while the preparation is parked behind live playback.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_reason: Option<String>,
    /// Size of the finished artifact, once it exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_size: Option<i64>,
    /// The preparation's owner-visible failure reason, when it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl DownloadUpdated {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "download.updated";
}

impl DomainEvent for DownloadUpdated {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn audience(&self) -> EventAudience {
        EventAudience::User(self.owner.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted whenever an on-demand job changes state: enqueued, claimed,
/// progress reported, parked/waiting, cancel requested, retried, or terminal.
///
/// Admin-audience and payload-minimal: no subject path/title and no owner
/// identity. The payload is a live-update hint — the job row remains the
/// source of truth, and the admin panel still polls it as a fallback.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct JobUpdated {
    pub job_id: JobId,
    /// Stable catalog token (e.g. `download_transcode`). Never a user title.
    pub kind: String,
    pub status: JobStatus,
    pub attempts: i64,
    pub interruptions: i64,
    /// Last persisted progress snapshot, when the job has reported any.
    pub progress: Option<JobProgressSnapshot>,
    /// Set while a `queued` job is deliberately parked.
    pub waiting_reason: Option<WaitingReason>,
}

/// Numeric progress carried by [`JobUpdated`].
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct JobProgressSnapshot {
    pub done: i64,
    pub total: Option<i64>,
    pub unit: ProgressUnit,
    pub rate: Option<f64>,
}

impl JobUpdated {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "job.updated";
}

impl DomainEvent for JobUpdated {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Numeric progress carried by [`DownloadUpdated`].
///
/// Mirrors the API's `DownloadProgressResponse` so a client parses one shape
/// whether it reads the REST snapshot or the live event.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct DownloadProgress {
    /// Work completed, in `unit` units.
    pub done: i64,
    /// Total work when known (e.g. the probed duration in microseconds).
    pub total: Option<i64>,
    /// `us` | `bytes` | `items` | `percent`.
    pub unit: &'static str,
    /// Throughput in `unit` units per second, when the encoder reports it.
    pub rate: Option<f64>,
    /// `done / total` as a percentage, clamped to `0..=100`.
    pub percent: Option<f64>,
}

impl DownloadProgress {
    /// Build the snapshot from the job's persisted numeric fields.
    pub fn new(done: i64, total: Option<i64>, unit: &'static str, rate: Option<f64>) -> Self {
        Self {
            done,
            total,
            unit,
            rate,
            percent: progress_percent(done, total),
        }
    }
}

fn progress_percent(done: i64, total: Option<i64>) -> Option<f64> {
    match total {
        Some(total) if total > 0 => Some((done as f64 / total as f64 * 100.0).clamp(0.0, 100.0)),
        _ => None,
    }
}

/// Whether an event is a high-frequency live-state hint rather than an audit
/// fact.
///
/// Subscribers that persist or forward history (activity feed, webhooks) skip
/// transient events; the terminal transition of the same job/download still
/// lands. This keeps a 1/s progress tick from flooding the 10k-row activity
/// feed or an admin-configured webhook while preserving "it finished" audit
/// facts.
pub fn is_transient(event: &dyn DomainEvent) -> bool {
    if let Some(e) = event.as_any().downcast_ref::<JobUpdated>() {
        return e.status.is_active();
    }
    if let Some(e) = event.as_any().downcast_ref::<DownloadUpdated>() {
        return matches!(e.status.as_str(), "queued" | "waiting" | "preparing");
    }
    false
}

/// Emitted after a media item's metadata is (re)written by a provider.
///
/// Published by [`EnrichmentService::enrich_item`](crate::services::EnrichmentService::enrich_item)
/// after a successful enrichment commit.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ItemMetadataUpdated {
    /// The media item whose metadata changed.
    pub item_id: ItemId,
    /// The provider that supplied the metadata (e.g. "tmdb", "tvdb").
    pub provider: String,
}

impl ItemMetadataUpdated {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "item.metadata_updated";
}

impl DomainEvent for ItemMetadataUpdated {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted periodically during a bulk enrichment run.
///
/// Subscribers (logging, metrics, UI) receive progress updates without
/// polling. Published every N items (N=1 for small libraries, N=100 for large).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BulkEnrichmentProgress {
    /// The library being enriched.
    pub library_id: LibraryId,
    /// Items processed so far.
    pub done: u64,
    /// Total items to process.
    pub total: u64,
    /// Items successfully enriched in this run.
    pub enriched: u64,
    /// Items skipped (already had metadata with needs_review=false).
    pub skipped: u64,
    /// Items that failed enrichment.
    pub failed: u64,
    /// Episodes written by show-first enrichment (TV libraries) — separate from
    /// `done`/`total` so a show-driven run reports meaningful progress without
    /// inflating the per-item counters (D7).
    pub episodes_written: u64,
    /// Shows successfully enriched by show-first runs (TV libraries). Show
    /// tasks are excluded from the per-item counters, so a TV run's real
    /// failure rate lives here + `shows_failed` (Issue 4).
    pub shows_done: u64,
    /// Shows whose full-harvest enrichment failed or timed out (Issue 4).
    pub shows_failed: u64,
    /// Filesystem paths of items that failed (empty when none).
    pub failed_paths: Vec<String>,
    /// Terminal marker: `true` ONLY on the event published when the run
    /// finalizes (library `enrichment_status` flipped to done). Regular ticks
    /// carry `false`. The SSE frontend keys its "is the background run still
    /// active?" gate off this, because a show-first (TV) run reports
    /// `done=0/total=0` on every tick — the item counters can't distinguish
    /// the final event from the first.
    pub run_complete: bool,
}

impl BulkEnrichmentProgress {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "enrichment.progress";
}

impl DomainEvent for BulkEnrichmentProgress {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted periodically while [`ProbeService`](crate::services::ProbeService)
/// probes a batch of files in parallel.
///
/// Published from the batch collector as each probe task completes, so
/// subscribers see live progress during the otherwise-silent probe phase.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ProbeBatchProgress {
    /// The library being probed.
    pub library_id: LibraryId,
    /// Probe tasks finished so far (including failures).
    pub done: u64,
    /// Total probe tasks in the batch.
    pub total: u64,
    /// Tasks that stored fresh probe data (newly probed).
    pub probed: u64,
    /// Tasks that were skipped (data already fresh — probe-if-missing).
    pub already_fresh: u64,
    /// Tasks whose probe or store failed.
    pub failed: u64,
}

impl ProbeBatchProgress {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "probe.batch_progress";
}

impl DomainEvent for ProbeBatchProgress {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted when a client begins streaming a media item.
///
/// Published by the streaming handler after the playback session row is
/// created. Subscribers (analytics, WebSocket notifications, …) can react
/// without the streaming handler knowing about them.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct StreamStarted {
    /// The user who started the stream.
    pub user_id: UserId,
    /// The media item being streamed.
    pub item_id: ItemId,
    /// Always 0.0 — position tracking is the player's job via
    /// `PUT /items/{id}/playback-state`.
    pub position_seconds: f64,
}

impl StreamStarted {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "stream.started";
}

impl DomainEvent for StreamStarted {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted when a scan pipeline starts for a library.
///
/// The pipeline is walk → enqueue into the enrichment/probe pools, driven by
/// the [`ScanOrchestratorService`](crate::scanner::ScanOrchestratorService).
/// Trickplay generation is deliberately OUTSIDE this pipeline (user decision
/// 2026-08-30): it is fed on-demand and by the manual admin pass, never by
/// scans.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanStarted {
    /// The library being scanned.
    pub library_id: LibraryId,
}

impl ScanStarted {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "scan.started";
}

impl DomainEvent for ScanStarted {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted periodically while the filesystem walk discovers files.
///
/// The walk cannot know its total up front, so this carries the cumulative
/// count — the UI shows "Finding files… · N found", not a fake ratio.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanWalkProgress {
    /// The library being scanned.
    pub library_id: LibraryId,
    /// Files with a matching extension found so far.
    pub files_found: u64,
}

impl ScanWalkProgress {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "scan.walk_progress";
}

impl DomainEvent for ScanWalkProgress {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted when a scan pipeline's walk phase completes for a library.
/// Enrichment and probing run as independent background pools and publish
/// their own progress events — this event signals only that the filesystem
/// walk finished and items were enqueued.
///
/// Published by the orchestrator after it has persisted `last_scan_at`
/// and returned the status to `idle`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ScanCompleted {
    /// The library that was scanned.
    pub library_id: LibraryId,
    /// The filesystem scan summary (inserts, updates, missing files, …).
    pub scan: ScanReport,
    /// Wall-clock duration of the walk phase in seconds.
    pub duration_secs: u64,
}

impl ScanCompleted {
    /// Stable event name for subscribers.
    pub const EVENT_NAME: &'static str = "scan.completed";
}

impl DomainEvent for ScanCompleted {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted when trickplay sprite generation succeeds for a single item.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TrickplayGenerated {
    pub item_id: ItemId,
    pub library_id: LibraryId,
    pub frame_count: u32,
    pub elapsed_ms: u64,
    pub hwaccel_used: bool,
}

impl TrickplayGenerated {
    pub const EVENT_NAME: &'static str = "trickplay.generated";
}

impl DomainEvent for TrickplayGenerated {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted when trickplay sprite generation fails for a single item.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TrickplayFailed {
    pub item_id: ItemId,
    pub library_id: LibraryId,
    pub reason: String,
}

impl TrickplayFailed {
    pub const EVENT_NAME: &'static str = "trickplay.failed";
}

impl DomainEvent for TrickplayFailed {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Emitted periodically during batch trickplay generation.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TrickplayBatchProgress {
    pub library_id: LibraryId,
    pub done: u64,
    pub total: u64,
    pub generated: u64,
    pub already_fresh: u64,
    pub failed: u64,
}

impl TrickplayBatchProgress {
    pub const EVENT_NAME: &'static str = "trickplay.batch_progress";
}

impl DomainEvent for TrickplayBatchProgress {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ItemId;
    use crate::scanner::ScanReport;

    /// Test subscriber that records the names of events it was interested in.
    #[derive(Clone)]
    struct RecordingSubscriber {
        seen: Arc<Mutex<Vec<&'static str>>>,
        interest_prefix: &'static str,
    }

    #[async_trait]
    impl EventSubscriber for RecordingSubscriber {
        fn interested_in(&self, event: &dyn DomainEvent) -> bool {
            event.event_name().starts_with(self.interest_prefix)
        }

        async fn handle(&self, event: &dyn DomainEvent) {
            self.seen.lock().unwrap().push(event.event_name());
        }
    }

    fn scanned_event() -> LibraryScanned {
        LibraryScanned {
            library_id: LibraryId::new(),
            report: ScanReport {
                files_found: 3,
                files_inserted: 3,
                files_skipped: 0,
                files_updated: 0,
                files_marked_missing: 0,
                files_reappeared: 0,
                issues: Vec::new(),
            },
        }
    }

    #[tokio::test]
    async fn publish_delivers_to_interested_subscribers() {
        let seen: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        let mut bus = EventBus::new();
        bus.subscribe(RecordingSubscriber {
            seen: seen.clone(),
            interest_prefix: "library",
        });

        bus.publish(&scanned_event()).await;

        let seen = seen.lock().unwrap();
        assert_eq!(*seen, vec!["library.scanned"]);
    }

    #[tokio::test]
    async fn publish_skips_uninterested_subscribers() {
        let seen: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        let mut bus = EventBus::new();
        bus.subscribe(RecordingSubscriber {
            seen: seen.clone(),
            interest_prefix: "item",
        });

        bus.publish(&scanned_event()).await;

        assert!(seen.lock().unwrap().is_empty(), "no event delivered");
    }

    #[test]
    fn event_names_are_stable() {
        assert_eq!(LibraryScanned::EVENT_NAME, "library.scanned");
        assert_eq!(ItemMetadataUpdated::EVENT_NAME, "item.metadata_updated");
        assert_eq!(BulkEnrichmentProgress::EVENT_NAME, "enrichment.progress");
        assert_eq!(ProbeBatchProgress::EVENT_NAME, "probe.batch_progress");
        assert_eq!(StreamStarted::EVENT_NAME, "stream.started");
        assert_eq!(ScanStarted::EVENT_NAME, "scan.started");
        assert_eq!(ScanWalkProgress::EVENT_NAME, "scan.walk_progress");
        assert_eq!(ScanCompleted::EVENT_NAME, "scan.completed");
        assert_eq!(DownloadUpdated::EVENT_NAME, "download.updated");
        assert_eq!(TrickplayGenerated::EVENT_NAME, "trickplay.generated");
        assert_eq!(TrickplayFailed::EVENT_NAME, "trickplay.failed");
        assert_eq!(
            TrickplayBatchProgress::EVENT_NAME,
            "trickplay.batch_progress"
        );
        assert_eq!(JobUpdated::EVENT_NAME, "job.updated");
        assert_eq!(scanned_event().event_name(), "library.scanned");
        assert_eq!(
            ItemMetadataUpdated {
                item_id: ItemId::new(),
                provider: "tmdb".to_owned(),
            }
            .event_name(),
            "item.metadata_updated"
        );
    }

    #[test]
    fn subscriber_count_tracks_registrations() {
        let mut bus = EventBus::new();
        assert_eq!(bus.subscriber_count(), 0);

        let seen: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        bus.subscribe(RecordingSubscriber {
            seen,
            interest_prefix: "library",
        });
        bus.subscribe(RecordingSubscriber {
            seen: Arc::new(Mutex::new(Vec::new())),
            interest_prefix: "item",
        });

        assert_eq!(bus.subscriber_count(), 2);
    }

    #[tokio::test]
    async fn subscribers_can_downcast_to_concrete_event() {
        let mut bus = EventBus::new();
        let subscriber = DowncastingSubscriber::default();
        bus.subscribe(subscriber.clone());

        let event = scanned_event();
        bus.publish(&event).await;

        let captured = subscriber.captured.lock().unwrap();
        let captured = captured.as_ref().expect("LibraryScanned captured");
        assert_eq!(captured.library_id, event.library_id);
        assert_eq!(captured.report.files_inserted, 3);
    }

    /// Subscriber that downcasts the event to its concrete type.
    #[derive(Default, Clone)]
    struct DowncastingSubscriber {
        captured: Arc<Mutex<Option<LibraryScanned>>>,
    }

    #[async_trait]
    impl EventSubscriber for DowncastingSubscriber {
        fn interested_in(&self, event: &dyn DomainEvent) -> bool {
            event.event_name() == LibraryScanned::EVENT_NAME
        }

        async fn handle(&self, event: &dyn DomainEvent) {
            let concrete = event.as_any().downcast_ref::<LibraryScanned>().unwrap();
            *self.captured.lock().unwrap() = Some(concrete.clone());
        }
    }

    #[test]
    fn download_updated_is_scoped_to_its_owner() {
        let owner = UserId::new();
        let other = UserId::new();
        let event = DownloadUpdated {
            owner: owner.clone(),
            download_id: DownloadId::new(),
            status: "preparing".to_owned(),
            progress: Some(DownloadProgress::new(
                60_000_000,
                Some(120_000_000),
                "us",
                Some(2.0),
            )),
            waiting_reason: None,
            file_size: None,
            error: None,
        };

        // Exactly one recipient: the row's owner, never admin/authenticated-wide.
        assert_eq!(event.audience(), EventAudience::User(owner.clone()));
        let envelope = EventEnvelope::new(
            event.event_name(),
            event.audience(),
            serde_json::to_string(&event).expect("serialize"),
        );
        assert!(envelope.visible_to(&owner, false));
        assert!(!envelope.visible_to(&other, true));
    }

    #[test]
    fn download_progress_mirrors_the_api_percentage() {
        let half = DownloadProgress::new(50, Some(200), "us", None);
        assert_eq!(half.percent, Some(25.0));

        let unknown_total = DownloadProgress::new(50, None, "us", None);
        assert_eq!(unknown_total.percent, None, "no total means no percentage");

        let over = DownloadProgress::new(300, Some(200), "us", None);
        assert_eq!(over.percent, Some(100.0), "clamped, never above 100");
    }

    #[test]
    fn event_envelope_audience_matches_the_viewer() {
        let viewer = UserId::new();
        let other = UserId::new();
        let party = PartyId::new();

        let admin = EventEnvelope::new("a", EventAudience::Admin, "{}");
        assert!(admin.visible_to(&viewer, true));
        assert!(!admin.visible_to(&viewer, false));

        let public = EventEnvelope::new("b", EventAudience::Authenticated, "{}");
        assert!(public.visible_to(&viewer, false));
        assert!(public.visible_to(&other, true));

        let personal = EventEnvelope::new("c", EventAudience::User(viewer.clone()), "{}");
        assert!(personal.visible_to(&viewer, false));
        assert!(!personal.visible_to(&other, true));

        let room = EventEnvelope::new("d", EventAudience::Party(party), "{}");
        assert!(!room.visible_to(&viewer, true));
        assert!(!room.visible_to(&viewer, false));
    }

    #[test]
    fn transient_events_are_progress_but_terminal_events_are_audit_facts() {
        let job = |status| JobUpdated {
            job_id: JobId::new(),
            kind: "download_transcode".to_owned(),
            status,
            attempts: 0,
            interruptions: 0,
            progress: Some(JobProgressSnapshot {
                done: 1,
                total: Some(2),
                unit: ProgressUnit::Percent,
                rate: None,
            }),
            waiting_reason: None,
        };
        assert!(is_transient(&job(JobStatus::Queued)));
        assert!(is_transient(&job(JobStatus::Running)));
        assert!(!is_transient(&job(JobStatus::Succeeded)));
        assert!(!is_transient(&job(JobStatus::Failed)));
        assert!(!is_transient(&job(JobStatus::Cancelled)));

        let download = |status: &str| DownloadUpdated {
            owner: UserId::new(),
            download_id: DownloadId::new(),
            status: status.to_owned(),
            progress: None,
            waiting_reason: None,
            file_size: None,
            error: None,
        };
        assert!(is_transient(&download("queued")));
        assert!(is_transient(&download("waiting")));
        assert!(is_transient(&download("preparing")));
        assert!(!is_transient(&download("ready")));
        assert!(!is_transient(&download("failed")));
        assert!(!is_transient(&download("cancelled")));
    }
}

pub mod subscribers;
