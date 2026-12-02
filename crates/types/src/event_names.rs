//! Stable realtime event names.
//!
//! These enums are the machine-readable contract for the SSE event names. The
//! backend publishes the same strings from `crates/core/src/events/mod.rs`;
//! the OpenAPI schema generated from these types gives every client a
//! compile-time list instead of a hand-maintained string array.
//!
//! Presence (`party.created`) is intentionally separate from the room
//! lifecycle enum: it is a viewer-scoped discovery hint, not a room-channel
//! event.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Names of events published on the viewer-scoped `/api/v1/events` stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
pub enum DomainEventName {
    #[serde(rename = "library.scanned")]
    LibraryScanned,
    #[serde(rename = "settings.updated")]
    SettingsUpdated,
    #[serde(rename = "session.revoked")]
    SessionRevoked,
    #[serde(rename = "backup.created")]
    BackupCreated,
    #[serde(rename = "backup.restored")]
    BackupRestored,
    #[serde(rename = "scan_schedule.updated")]
    ScanScheduleUpdated,
    #[serde(rename = "scheduled_task.updated")]
    ScheduledTaskUpdated,
    #[serde(rename = "job.updated")]
    JobUpdated,
    #[serde(rename = "item.metadata_updated")]
    ItemMetadataUpdated,
    #[serde(rename = "download.updated")]
    DownloadUpdated,
    #[serde(rename = "enrichment.progress")]
    EnrichmentProgress,
    #[serde(rename = "probe.batch_progress")]
    ProbeBatchProgress,
    #[serde(rename = "stream.started")]
    StreamStarted,
    #[serde(rename = "scan.started")]
    ScanStarted,
    #[serde(rename = "scan.walk_progress")]
    ScanWalkProgress,
    #[serde(rename = "scan.completed")]
    ScanCompleted,
    #[serde(rename = "trickplay.generated")]
    TrickplayGenerated,
    #[serde(rename = "trickplay.failed")]
    TrickplayFailed,
    #[serde(rename = "trickplay.batch_progress")]
    TrickplayBatchProgress,
}

impl DomainEventName {
    pub const ALL: &'static [DomainEventName] = &[
        Self::LibraryScanned,
        Self::SettingsUpdated,
        Self::SessionRevoked,
        Self::BackupCreated,
        Self::BackupRestored,
        Self::ScanScheduleUpdated,
        Self::ScheduledTaskUpdated,
        Self::JobUpdated,
        Self::ItemMetadataUpdated,
        Self::DownloadUpdated,
        Self::EnrichmentProgress,
        Self::ProbeBatchProgress,
        Self::StreamStarted,
        Self::ScanStarted,
        Self::ScanWalkProgress,
        Self::ScanCompleted,
        Self::TrickplayGenerated,
        Self::TrickplayFailed,
        Self::TrickplayBatchProgress,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LibraryScanned => "library.scanned",
            Self::SettingsUpdated => "settings.updated",
            Self::SessionRevoked => "session.revoked",
            Self::BackupCreated => "backup.created",
            Self::BackupRestored => "backup.restored",
            Self::ScanScheduleUpdated => "scan_schedule.updated",
            Self::ScheduledTaskUpdated => "scheduled_task.updated",
            Self::JobUpdated => "job.updated",
            Self::ItemMetadataUpdated => "item.metadata_updated",
            Self::DownloadUpdated => "download.updated",
            Self::EnrichmentProgress => "enrichment.progress",
            Self::ProbeBatchProgress => "probe.batch_progress",
            Self::StreamStarted => "stream.started",
            Self::ScanStarted => "scan.started",
            Self::ScanWalkProgress => "scan.walk_progress",
            Self::ScanCompleted => "scan.completed",
            Self::TrickplayGenerated => "trickplay.generated",
            Self::TrickplayFailed => "trickplay.failed",
            Self::TrickplayBatchProgress => "trickplay.batch_progress",
        }
    }
}

/// Names of events on the membership-scoped party room channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
pub enum PartyEventName {
    #[serde(rename = "party.updated")]
    Updated,
    #[serde(rename = "party.transport")]
    Transport,
    #[serde(rename = "party.live")]
    Live,
    #[serde(rename = "party.chat")]
    Chat,
    #[serde(rename = "party.ended")]
    Ended,
}

impl PartyEventName {
    pub const ALL: &'static [PartyEventName] = &[
        Self::Updated,
        Self::Transport,
        Self::Live,
        Self::Chat,
        Self::Ended,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Updated => "party.updated",
            Self::Transport => "party.transport",
            Self::Live => "party.live",
            Self::Chat => "party.chat",
            Self::Ended => "party.ended",
        }
    }
}

/// Names of presence hints delivered on the viewer stream.
///
/// `party.ended` is also a room-channel event; this union is for the
/// viewer-scoped discovery hints (the generated names the web hook uses).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
pub enum PresenceEventName {
    #[serde(rename = "party.created")]
    PartyCreated,
    #[serde(rename = "party.ended")]
    PartyEnded,
}

impl PresenceEventName {
    pub const ALL: &'static [PresenceEventName] = &[Self::PartyCreated, Self::PartyEnded];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PartyCreated => "party.created",
            Self::PartyEnded => "party.ended",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_event_names_are_unique_and_serialize_to_their_strings() {
        let mut seen = std::collections::HashSet::new();
        for name in PresenceEventName::ALL {
            assert!(
                seen.insert(*name),
                "duplicate presence event name: {name:?}"
            );
            let json = serde_json::to_string(name).expect("serialize");
            assert_eq!(json, format!("\"{}\"", name.as_str()));
        }
    }

    #[test]
    fn domain_event_names_are_unique_and_serialize_to_their_strings() {
        let mut seen = std::collections::HashSet::new();
        for name in DomainEventName::ALL {
            assert!(seen.insert(*name), "duplicate domain event name: {name:?}");
            let json = serde_json::to_string(name).expect("serialize");
            assert_eq!(json, format!("\"{}\"", name.as_str()));
        }
    }

    #[test]
    fn party_event_names_are_unique_and_serialize_to_their_strings() {
        let mut seen = std::collections::HashSet::new();
        for name in PartyEventName::ALL {
            assert!(seen.insert(*name), "duplicate party event name: {name:?}");
            let json = serde_json::to_string(name).expect("serialize");
            assert_eq!(json, format!("\"{}\"", name.as_str()));
        }
    }
}
