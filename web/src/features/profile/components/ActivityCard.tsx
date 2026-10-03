import { strings } from "@/lib/strings";
import { useMyStats } from "@/features/profile/hooks/use-profile";

function formatHours(seconds: number): string {
  const hours = seconds / 3600;
  if (hours < 1) return `${Math.round(seconds / 60)}m`;
  return `${Math.round(hours * 10) / 10}h`;
}

/** Personal, non-gamified watch summary — totals plus a gentle six-month bar. */
export function ActivityCard() {
  const { data, isLoading, isError } = useMyStats();

  if (isLoading) {
    return <p className="text-sm text-on-surface-variant">{strings.profile.loading}</p>;
  }
  if (isError || !data) {
    return <p className="text-sm text-error">{strings.profile.preferences.loadError}</p>;
  }
  if (data.total_completed_items === 0 && data.total_watched_seconds === 0) {
    return <p className="text-sm text-on-surface-variant">{strings.profile.activity.empty}</p>;
  }

  const maxWatched = Math.max(1, ...data.monthly.map((month) => month.watched_seconds));

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap gap-6">
        <div>
          <p className="text-headline-md font-headline-md text-on-surface">
            {formatHours(data.total_watched_seconds)}
          </p>
          <p className="text-xs text-on-surface-variant">{strings.profile.activity.watched}</p>
        </div>
        <div>
          <p className="text-headline-md font-headline-md text-on-surface">
            {data.total_completed_items}
          </p>
          <p className="text-xs text-on-surface-variant">
            {strings.profile.activity.completed(data.total_completed_items)}
          </p>
        </div>
      </div>
      <div>
        <p className="mb-2 text-xs uppercase tracking-wider text-on-surface-variant">
          {strings.profile.activity.lastSixMonths}
        </p>
        <div className="flex h-20 items-end gap-2">
          {data.monthly.map((month) => (
            <div
              key={month.month}
              title={`${month.month}: ${formatHours(month.watched_seconds)}`}
              className="flex-1 rounded-t bg-accent-sea-glass/40"
              style={{ height: `${Math.max(4, (month.watched_seconds / maxWatched) * 100)}%` }}
            />
          ))}
        </div>
      </div>
    </div>
  );
}
