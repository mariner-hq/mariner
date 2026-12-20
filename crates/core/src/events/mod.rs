//! In-process domain events.
//!
//! Business actions publish facts that already happened; subscribers (indexing,
//! notifications, metrics) react without the publisher knowing them. Subscribers
//! run sequentially on the publisher's task and must contain their own errors.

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

/// Who may receive an event on a viewer-scoped stream. Transports must filter
/// every event against the connection's viewer; the default audience is the
/// narrowest so a new event cannot leak to non-admins by accident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventAudience {
    Admin,
    Authenticated,
    User(UserId),
    /// A party room channel. Never valid on the global viewer stream; the
    /// party route owns its own membership gate.
    Party(PartyId),
}

/// One serialized event ready for a realtime transport. The name avoids a JSON
/// re-parse for routing; `audience` is the delivery contract, not the client's.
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
    fn event_name(&self) -> &'static str;

    /// Defaults to [`EventAudience::Admin`] (deny by default).
    fn audience(&self) -> EventAudience {
        EventAudience::Admin
    }

    fn as_any(&self) -> &dyn Any;
}

/// A subscriber registered on the bus. `handle` runs on the publisher's task,
/// so it must be `Send`.
#[async_trait]
pub trait EventSubscriber: Send + Sync + 'static {
    fn interested_in(&self, event: &dyn DomainEvent) -> bool;

    async fn handle(&self, event: &dyn DomainEvent);
}

/// In-process event bus. Cheap to clone (subscribers are shared via `Arc`), so
/// `AppState`, the scanner and others can each hold one.
#[derive(Clone, Default)]
pub struct EventBus {
    subscribers: Vec<Arc<dyn EventSubscriber>>,
}

impl EventBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&mut self, subscriber: impl EventSubscriber) {
        self.subscribers.push(Arc::new(subscriber));
    }

    /// Publishes to every interested subscriber in registration order.
    pub async fn publish(&self, event: &dyn DomainEvent) {
        for subscriber in &self.subscribers {
            if subscriber.interested_in(event) {
                subscriber.handle(event).await;
            }
        }
    }

    pub fn subscriber_count(&self) -> usize {
        self.subscribers.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LibraryScanned {
    pub library_id: LibraryId,
    pub report: ScanReport,
}

impl LibraryScanned {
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

/// Carries only the changed `{key, value}`; the shared bus must not leak more.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SettingsUpdated {
    pub key: String,
    pub value: serde_json::Value,
}

impl SettingsUpdated {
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

/// Carries no token and no user id: revoking by token is the point, and the
/// public stream must not leak who was revoked.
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

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BackupCreated {
    pub backup_id: String,
    pub size_bytes: i64,
}

impl BackupCreated {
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

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BackupRestored {
    pub backup_id: String,
}

impl BackupRestored {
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

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanScheduleUpdated {
    pub library_id: String,
}

impl ScanScheduleUpdated {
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

/// Payload-minimal (no scope details) so it is safe on the public stream.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScheduledTaskUpdated {
    pub task_id: String,
}

impl ScheduledTaskUpdated {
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

/// Delivered only to the row's owner ([`EventAudience::User`]); the payload
/// carries no media path, title or other account. A removed row publishes
/// `cancelled` because the terminal vocabulary has no `removed`.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct DownloadUpdated {
    /// Delivery recipient; never serialized (the payload must not carry identity).
    #[serde(skip)]
    pub owner: UserId,
    pub download_id: DownloadId,
    /// `queued` | `waiting` | `preparing` | `ready` | `failed` | `cancelled`.
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<DownloadProgress>,
    /// `playback_active` while the preparation is parked behind live playback.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_size: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl DownloadUpdated {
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

/// Admin-audience and payload-minimal (no subject path/title, no owner). It is
/// a live-update hint; the job row stays the source of truth.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct JobUpdated {
    pub job_id: JobId,
    /// Stable catalog token (e.g. `download_transcode`). Never a user title.
    pub kind: String,
    pub status: JobStatus,
    pub attempts: i64,
    pub interruptions: i64,
    pub progress: Option<JobProgressSnapshot>,
    /// Set while a `queued` job is deliberately parked.
    pub waiting_reason: Option<WaitingReason>,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct JobProgressSnapshot {
    pub done: i64,
    pub total: Option<i64>,
    pub unit: ProgressUnit,
    pub rate: Option<f64>,
}

impl JobUpdated {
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

/// Mirrors the API's `DownloadProgressResponse`, so a client parses one shape
/// whether it reads the REST snapshot or the live event.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct DownloadProgress {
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
/// fact. Subscribers that persist history skip these; the terminal event still
/// lands, so a 1/s tick cannot flood the activity feed or a webhook.
pub fn is_transient(event: &dyn DomainEvent) -> bool {
    if let Some(e) = event.as_any().downcast_ref::<JobUpdated>() {
        return e.status.is_active();
    }
    if let Some(e) = event.as_any().downcast_ref::<DownloadUpdated>() {
        return matches!(e.status.as_str(), "queued" | "waiting" | "preparing");
    }
    false
}

/// Published by [`EnrichmentService::enrich_item`](crate::services::EnrichmentService::enrich_item)
/// after a successful enrichment commit.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ItemMetadataUpdated {
    pub item_id: ItemId,
    pub provider: String,
}

impl ItemMetadataUpdated {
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

/// Subscribers get progress without polling; published every N items (1 for
/// small libraries, 100 for large).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BulkEnrichmentProgress {
    pub library_id: LibraryId,
    pub done: u64,
    pub total: u64,
    pub enriched: u64,
    /// Items skipped (already had metadata with needs_review=false).
    pub skipped: u64,
    pub failed: u64,
    /// Episodes written by show-first enrichment; kept separate so those runs
    /// do not inflate the per-item counters.
    pub episodes_written: u64,
    /// Shows enriched by show-first runs; show tasks are excluded from the
    /// per-item counters, so TV failure rates live here and in `shows_failed`.
    pub shows_done: u64,
    /// Shows whose full-harvest enrichment failed or timed out.
    pub shows_failed: u64,
    pub failed_paths: Vec<String>,
    /// `true` only on the event published when the run finalizes (library
    /// `enrichment_status` flipped to done). The SSE frontend keys its "still
    /// running?" gate off this, because a show-first run reports
    /// `done=0/total=0` on every tick.
    pub run_complete: bool,
}

impl BulkEnrichmentProgress {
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

/// Published as each probe task completes, so subscribers see live progress
/// during the otherwise-silent probe phase.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ProbeBatchProgress {
    pub library_id: LibraryId,
    /// Probe tasks finished so far (including failures).
    pub done: u64,
    pub total: u64,
    pub probed: u64,
    /// Tasks that were skipped (data already fresh — probe-if-missing).
    pub already_fresh: u64,
    pub failed: u64,
    /// `true` only on the event published once the tracked run finalizes and
    /// the library `probe_status` write has landed. Standalone `probe_batch`
    /// ticks always carry `false`. The UI keys its completion gate off this
    /// rather than `done >= total`, because `total` is the accepted batch
    /// total and can equal `done` before finalization.
    pub run_complete: bool,
}

impl ProbeBatchProgress {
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

/// Published after the playback session row is created.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct StreamStarted {
    pub user_id: UserId,
    pub item_id: ItemId,
    /// Always 0.0 — position tracking is the player's job via
    /// `PUT /items/{id}/playback-state`.
    pub position_seconds: f64,
}

impl StreamStarted {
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

/// Pipeline is walk → enqueue into the enrichment/probe pools. Trickplay is
/// deliberately outside it (fed on demand and by the manual admin pass).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanStarted {
    pub library_id: LibraryId,
}

impl ScanStarted {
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

/// The walk cannot know its total up front, so this carries a cumulative count
/// — the UI shows "N found", never a ratio.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanWalkProgress {
    pub library_id: LibraryId,
    pub files_found: u64,
}

impl ScanWalkProgress {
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

/// Signals only that the walk finished and items were enqueued; enrichment and
/// probing publish their own progress. Published after `last_scan_at` is
/// persisted and the status returns to `idle`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ScanCompleted {
    pub library_id: LibraryId,
    pub scan: ScanReport,
    /// Wall-clock duration of the walk phase in seconds.
    pub duration_secs: u64,
}

impl ScanCompleted {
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

/// The scan or its scan-fed background work was cancelled. Published promptly
/// on acceptance; pool statuses settle as `cancelled` once in-flight tasks drain.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScanCancelled {
    pub library_id: LibraryId,
}

impl ScanCancelled {
    pub const EVENT_NAME: &'static str = "scan.cancelled";
}

impl DomainEvent for ScanCancelled {
    fn event_name(&self) -> &'static str {
        Self::EVENT_NAME
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ItemId;
    use crate::scanner::ScanReport;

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
                files_relinked: 0,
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
        assert_eq!(ScanCancelled::EVENT_NAME, "scan.cancelled");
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
