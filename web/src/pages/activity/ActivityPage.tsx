import { ActivityList } from "@/components/activity/activity-list";
import { EmptyState } from "@/components/ui/empty-state";
import { useActivityEntries } from "@/hooks/use-activity";
import { strings } from "@/lib/strings";

/** Full activity feed page (09). */
export function ActivityPage() {
  // Read state lives in the query cache (useActivityEntries) — the bell and
  // this page share one "mark all read" source and can't diverge.
  const { entries, markAllRead } = useActivityEntries();

  return (
    <div className="mx-auto max-w-2xl py-4">
      {entries.length === 0 ? (
        <EmptyState title={strings.activity.emptyTitle} body={strings.activity.emptyBody} />
      ) : (
        <ActivityList entries={entries} onMarkRead={markAllRead} />
      )}
    </div>
  );
}
