//! JSON serialization of domain events.
//!
//! The webhook, activity-feed, and SSE subscribers all need the event as a
//! JSON value. `DomainEvent` deliberately has no `Serialize` supertrait
//! (`as_any` stays object-safe), so the concrete types are downcast here —
//! the same linear-chain pattern `LoggingSubscriber` uses for logging.

use crate::events::{
    BackupCreated, BackupRestored, BulkEnrichmentProgress, DomainEvent, DownloadUpdated,
    ItemMetadataUpdated, JobUpdated, LibraryScanned, ProbeBatchProgress, ScanCompleted,
    ScanScheduleUpdated, ScanStarted, ScanWalkProgress, ScheduledTaskUpdated, SessionRevoked,
    SettingsUpdated, StreamStarted, TrickplayBatchProgress, TrickplayFailed, TrickplayGenerated,
};

/// Serialize any known event to a JSON object.
///
/// The stable event name is inserted into the object under `event`, so the
/// payload is self-describing everywhere it travels (SSE data, webhook body,
/// activity-feed row). Unknown event types return `None` — subscribers skip
/// them rather than inventing a shape.
pub fn serialize_event(event: &dyn DomainEvent) -> Option<serde_json::Value> {
    let mut value = match_event(event)?;
    if let Some(obj) = value.as_object_mut() {
        obj.insert(
            "event".to_owned(),
            serde_json::Value::String(event.event_name().to_owned()),
        );
    }
    Some(value)
}

/// Downcast `event` to each known concrete type and serialize it.
fn match_event(event: &dyn DomainEvent) -> Option<serde_json::Value> {
    if let Some(e) = event.as_any().downcast_ref::<LibraryScanned>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<ItemMetadataUpdated>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<DownloadUpdated>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<BulkEnrichmentProgress>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<ProbeBatchProgress>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<StreamStarted>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<ScanStarted>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<ScanWalkProgress>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<ScanCompleted>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<TrickplayGenerated>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<TrickplayFailed>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<TrickplayBatchProgress>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<SettingsUpdated>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<SessionRevoked>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<BackupCreated>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<BackupRestored>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<ScanScheduleUpdated>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<ScheduledTaskUpdated>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<JobUpdated>() {
        return serde_json::to_value(e).ok();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::{ScanIssue, ScanReport};
    use crate::{ItemId, LibraryId, UserId};

    fn scan_report() -> ScanReport {
        ScanReport {
            files_found: 3,
            files_inserted: 2,
            files_skipped: 1,
            files_updated: 0,
            files_marked_missing: 0,
            files_reappeared: 0,
            issues: vec![ScanIssue {
                path: "/mnt/broken.mkv".to_owned(),
                message: "permission denied".to_owned(),
            }],
        }
    }

    #[test]
    fn serialize_library_scanned_includes_event_name_and_report() {
        let event = LibraryScanned {
            library_id: LibraryId::parse_str("11111111-1111-4111-8111-111111111111").unwrap(),
            report: scan_report(),
        };

        let value = serialize_event(&event).expect("known event serializes");
        assert_eq!(value["event"], "library.scanned");
        assert_eq!(value["library_id"], "11111111-1111-4111-8111-111111111111");
        assert_eq!(value["report"]["files_inserted"], 2);
        assert_eq!(value["report"]["issues"][0]["path"], "/mnt/broken.mkv");
    }

    #[test]
    fn download_updated_serializes_the_state_without_the_owner() {
        let owner = UserId::new();
        let download_id = crate::DownloadId::new();
        let event = DownloadUpdated {
            owner: owner.clone(),
            download_id: download_id.clone(),
            status: "failed".to_owned(),
            progress: None,
            waiting_reason: Some("playback_active".to_owned()),
            file_size: None,
            error: Some("the copy could not be prepared".to_owned()),
        };

        let value = serialize_event(&event).expect("known event serializes");
        assert_eq!(value["event"], "download.updated");
        assert_eq!(value["download_id"], download_id.to_string());
        assert_eq!(value["status"], "failed");
        assert_eq!(value["waiting_reason"], "playback_active");
        assert_eq!(value["error"], "the copy could not be prepared");
        assert!(
            value.get("progress").is_none(),
            "absent progress is omitted"
        );
        assert!(value.get("file_size").is_none(), "absent size is omitted");
        assert!(
            value.get("owner").is_none() && !value.to_string().contains(owner.as_str()),
            "the recipient's identity never rides the payload"
        );
        // Delivery stays scoped to the owner.
        assert_eq!(event.audience(), crate::events::EventAudience::User(owner));
    }

    #[test]
    fn serialize_all_known_events() {
        let events: Vec<Box<dyn DomainEvent>> = vec![
            Box::new(LibraryScanned {
                library_id: LibraryId::new(),
                report: scan_report(),
            }),
            Box::new(ItemMetadataUpdated {
                item_id: ItemId::new(),
                provider: "tmdb".to_owned(),
            }),
            Box::new(DownloadUpdated {
                owner: UserId::new(),
                download_id: crate::DownloadId::new(),
                status: "ready".to_owned(),
                progress: Some(crate::events::DownloadProgress::new(
                    10,
                    Some(10),
                    "us",
                    None,
                )),
                waiting_reason: None,
                file_size: Some(1024),
                error: None,
            }),
            Box::new(BulkEnrichmentProgress {
                library_id: LibraryId::new(),
                done: 1,
                total: 2,
                enriched: 1,
                skipped: 0,
                failed: 0,
                episodes_written: 0,
                shows_done: 0,
                shows_failed: 0,
                failed_paths: vec![],
                run_complete: false,
            }),
            Box::new(ProbeBatchProgress {
                library_id: LibraryId::new(),
                done: 3,
                total: 3,
                probed: 2,
                already_fresh: 0,
                failed: 1,
            }),
            Box::new(StreamStarted {
                user_id: UserId::new(),
                item_id: ItemId::new(),
                position_seconds: 0.0,
            }),
            Box::new(ScanStarted {
                library_id: LibraryId::new(),
            }),
            Box::new(ScanWalkProgress {
                library_id: LibraryId::new(),
                files_found: 42,
            }),
            Box::new(ScanCompleted {
                library_id: LibraryId::new(),
                scan: scan_report(),
                duration_secs: 7,
            }),
            Box::new(TrickplayGenerated {
                item_id: ItemId::new(),
                library_id: LibraryId::new(),
                frame_count: 120,
                elapsed_ms: 3400,
                hwaccel_used: false,
            }),
            Box::new(TrickplayFailed {
                item_id: ItemId::new(),
                library_id: LibraryId::new(),
                reason: "ffmpeg exited with code 1".to_owned(),
            }),
            Box::new(TrickplayBatchProgress {
                library_id: LibraryId::new(),
                done: 5,
                total: 10,
                generated: 4,
                already_fresh: 0,
                failed: 1,
            }),
            // Admin-panel events (2026-08-15).
            Box::new(crate::events::SettingsUpdated {
                key: "log_level".to_owned(),
                value: serde_json::json!("debug"),
            }),
            Box::new(crate::events::SessionRevoked {}),
            Box::new(crate::events::BackupCreated {
                backup_id: crate::BackupId::new().to_string(),
                size_bytes: 1234,
            }),
            Box::new(crate::events::BackupRestored {
                backup_id: crate::BackupId::new().to_string(),
            }),
            Box::new(crate::events::ScanScheduleUpdated {
                library_id: LibraryId::new().to_string(),
            }),
            Box::new(crate::events::ScheduledTaskUpdated {
                task_id: "task-1".to_owned(),
            }),
            Box::new(crate::events::JobUpdated {
                job_id: crate::JobId::new(),
                kind: "trickplay".to_owned(),
                status: crate::JobStatus::Running,
                attempts: 1,
                interruptions: 0,
                progress: Some(crate::events::JobProgressSnapshot {
                    done: 5,
                    total: Some(10),
                    unit: crate::ProgressUnit::Items,
                    rate: Some(2.0),
                }),
                waiting_reason: None,
            }),
        ];

        for event in &events {
            let value = serialize_event(event.as_ref()).expect("known event serializes");
            assert_eq!(
                value["event"],
                event.event_name(),
                "payload must be self-describing"
            );
            assert!(
                crate::DomainEventName::ALL
                    .iter()
                    .any(|name| name.as_str() == event.event_name()),
                "{} is missing from DomainEventName",
                event.event_name()
            );
        }
    }

    /// A future, unknown event type — subscribers must skip it, not crash.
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

    #[test]
    fn unknown_event_returns_none() {
        assert!(serialize_event(&MysteryEvent).is_none());
    }
}
