import { ActivityList } from "@/components/activity/ActivityList";
import { PageLinks } from "@/components/navigation/PageLinks";
import { LoadingState } from "@/components/ui/LoadingState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { useActivityEntries } from "@/hooks/use-activity";
import { strings } from "@/lib/strings";

export function ActivityPage({ page = 1 }: { page?: number }) {
  // Read state lives in the query cache so the bell and this page can't diverge.
  const { entries, markAllRead, hasMore, isLoading, isError, refetch } = useActivityEntries(page);

  return (
    <div className="mx-auto max-w-2xl py-4">
      {isLoading ? <LoadingState label={strings.common.loading} /> : isError ? (
        <ErrorState title={strings.common.unknownError} action={<Button onClick={() => void refetch()}>{strings.error.retry}</Button>} />
      ) : entries.length === 0 ? (
        <EmptyState title={strings.activity.emptyTitle} body={strings.activity.emptyBody} />
      ) : (
        <ActivityList entries={entries} onMarkRead={markAllRead} />
      )}
      <PageLinks to="/activity" page={page} hasMore={hasMore} />
    </div>
  );
}
