import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

/** Human-readable labels for domain event names, keyed by the backend's stable
 *  names from `crates/core/src/events.rs` — one source for the activity list and
 *  the webhook picker. */

/** Every event name the backend can publish; the generated union is
 *  authoritative, and the array is the webhook picker's iteration order. */
export const EVENT_NAMES = [
  "library.scanned",
  "settings.updated",
  "session.revoked",
  "backup.created",
  "backup.restored",
  "scan_schedule.updated",
  "scheduled_task.updated",
  "job.updated",
  "item.metadata_updated",
  "download.updated",
  "enrichment.progress",
  "probe.batch_progress",
  "stream.started",
  "scan.started",
  "scan.walk_progress",
  "scan.completed",
  "scan.cancelled",
  "trickplay.generated",
  "trickplay.failed",
  "trickplay.batch_progress",
] as const satisfies readonly components["schemas"]["DomainEventName"][];

export type EventName = components["schemas"]["DomainEventName"];

export const EVENT_LABELS: Record<EventName, string> = {
  "library.scanned": strings.admin.events.libraryScanned,
  "settings.updated": strings.admin.events.settingsUpdated,
  "session.revoked": strings.admin.events.sessionRevoked,
  "backup.created": strings.admin.events.backupCreated,
  "backup.restored": strings.admin.events.backupRestored,
  "scan_schedule.updated": strings.admin.events.scanScheduleUpdated,
  "scheduled_task.updated": strings.admin.events.scheduledTaskUpdated,
  "job.updated": strings.admin.events.jobUpdated,
  "item.metadata_updated": strings.admin.events.itemMetadataUpdated,
  "download.updated": strings.admin.events.downloadUpdated,
  "enrichment.progress": strings.admin.events.enrichmentProgress,
  "probe.batch_progress": strings.admin.events.probeBatchProgress,
  "stream.started": strings.admin.events.streamStarted,
  "scan.started": strings.admin.events.scanStarted,
  "scan.walk_progress": strings.admin.events.scanWalkProgress,
  "scan.completed": strings.admin.events.scanCompleted,
  "scan.cancelled": strings.admin.events.scanCancelled,
  "trickplay.generated": strings.admin.events.trickplayGenerated,
  "trickplay.failed": strings.admin.events.trickplayFailed,
  "trickplay.batch_progress": strings.admin.events.trickplayBatchProgress,
};

/** Unknown names fall back to the raw value so future backend events stay
 *  visible, not blank. */
export function eventLabel(name: string): string {
  return EVENT_LABELS[name as EventName] ?? name;
}
