import { useState } from "react";
import { ActivityList } from "@/components/activity/activity-list";
import { EmptyState } from "@/components/ui/empty-state";
import { useActivityFeed } from "@/hooks/use-activity";
import { strings } from "@/lib/strings";

/** Full activity feed page (09). */
export function ActivityPage() {
  const { data: feed } = useActivityFeed();
  const [entries, setEntries] = useState(feed);

  function markAllRead() {
    setEntries((current) => current.map((entry) => ({ ...entry, unread: false })));
  }

  if (entries.length === 0) {
    return <EmptyState title={strings.activity.emptyTitle} body={strings.activity.emptyBody} />;
  }

  return (
    <div className="mx-auto max-w-2xl py-4">
      <ActivityList entries={entries} onMarkRead={markAllRead} />
    </div>
  );
}
