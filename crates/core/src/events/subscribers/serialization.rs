//! JSON serialization of domain events.
//!
//! The webhook, activity-feed, and SSE subscribers all need the event as a
//! JSON value. `DomainEvent` deliberately has no `Serialize` supertrait
//! (`as_any` stays object-safe), so the concrete types are downcast here —
//! the same linear-chain pattern `LoggingSubscriber` uses for logging.

use crate::events::{
    BackupCreated, BackupRestored, BulkEnrichmentProgress, DomainEvent, ItemMetadataUpdated,
    JobProgressChanged, JobStateChanged, LibraryScanned, ProbeBatchProgress, ScanCompleted,
    ScanScheduleUpdated, ScanStarted, ScanWalkProgress, SessionRevoked, SettingsUpdated,
    StreamStarted, TrickplayBatchProgress, TrickplayFailed, TrickplayGenerated,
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
    if let Some(e) = event.as_any().downcast_ref::<JobProgressChanged>() {
        return serde_json::to_value(e).ok();
    }
    if let Some(e) = event.as_any().downcast_ref::<JobStateChanged>() {
        return serde_json::to_value(e).ok();
    }
    None
}

#[cfg(test)]
mod job_event_tests {
    use super::*;

    #[test]
    fn job_events_carry_only_ids_and_numbers() {
        let progress = serialize_event(&JobProgressChanged {
            job_id: "job-1".to_owned(),
            done: 5,
            total: Some(10),
            unit: "us".to_owned(),
        })
        .expect("serialized");
        assert_eq!(progress["job_id"], "job-1");
        assert_eq!(progress["event"], "job.progress");
        // The stream is broadcast to every account: no identity fields.
        assert!(progress.get("subject").is_none());
        assert!(progress.get("owner_user_id").is_none());
        assert!(progress.get("kind").is_none());
        assert!(progress.get("error").is_none());

        let state = serialize_event(&JobStateChanged {
            job_id: "job-1".to_owned(),
            status: "succeeded".to_owned(),
        })
        .expect("serialized");
        assert_eq!(state["event"], "job.state");
        assert_eq!(state["status"], "succeeded");
        assert!(state.get("owner_user_id").is_none());
    }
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
    fn serialize_all_sixteen_known_events() {
        let events: Vec<Box<dyn DomainEvent>> = vec![
            Box::new(LibraryScanned {
                library_id: LibraryId::new(),
                report: scan_report(),
            }),
            Box::new(ItemMetadataUpdated {
                item_id: ItemId::new(),
                provider: "tmdb".to_owned(),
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
        ];

        for event in &events {
            let value = serialize_event(event.as_ref()).expect("known event serializes");
            assert_eq!(
                value["event"],
                event.event_name(),
                "payload must be self-describing"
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
