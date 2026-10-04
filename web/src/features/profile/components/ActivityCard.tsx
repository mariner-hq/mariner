import { strings } from "@/lib/strings";
import { cssVars } from "@/lib/utils";
import { useMyStats } from "@/features/profile/hooks/use-profile";

const HOURS_FORMAT = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 });

function formatHours(seconds: number): string {
  const hours = seconds / 3600;
  if (hours < 1) return `${Math.round(seconds / 60)}m`;
  return `${HOURS_FORMAT.format(hours)}h`;
}

/** Short, locale-aware month label from a `YYYY-MM` key. */
function monthLabel(month: string): string {
  const [year, index] = month.split("-").map(Number);
  return new Date(year, index - 1, 1).toLocaleDateString(undefined, { month: "short" });
}

/** Personal, non-gamified watch summary — totals plus a gentle six-month bar. */
export function ActivityCard() {
  const { data, isLoading, isError } = useMyStats();

  if (isLoading) {
    return <p className="text-sm text-on-surface-variant">{strings.profile.loading}</p>;
  }
  if (isError || !data) {
    return <p className="text-sm text-error">{strings.profile.activity.loadError}</p>;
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
        <div className="flex h-20 items-end gap-2" aria-hidden="true">
          {data.monthly.map((month) => (
            <div
              key={month.month}
              title={`${month.month}: ${formatHours(month.watched_seconds)}`}
              className="activity-bar-height flex-1 rounded-t bg-accent-sea-glass/40"
              style={cssVars({
                "--activity-bar-height": `${Math.max(4, (month.watched_seconds / maxWatched) * 100)}%`,
              })}
            />
          ))}
        </div>
        {/* Text equivalent so the chart's data is not colour/height-only.
            Mirrors the bars' flex geometry (same gap, each column `flex-1`) so
            every label sits under its own bar. */}
        <ul className="mt-2 flex gap-2 text-xs text-on-surface-variant">
          {data.monthly.map((month) => (
            <li key={month.month} className="flex min-w-0 flex-1 flex-col items-center">
              <span className="truncate">{monthLabel(month.month)}</span>
              <span className="truncate">{formatHours(month.watched_seconds)}</span>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}
