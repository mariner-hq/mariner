import { ActivityList } from "@/components/activity/ActivityList";
import { EmptyState } from "@/components/ui/EmptyState";
import { useActivityEntries } from "@/hooks/use-activity";
import { strings } from "@/lib/strings";

export function ActivityPage() {
  // Read state lives in the query cache so the bell and this page can't diverge.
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
