import { WatchBarChart } from "@/components/charts/WatchBarChart";
import { strings } from "@/lib/strings";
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
        <WatchBarChart
          data={data.monthly.map((month) => ({
            key: month.month,
            label: monthLabel(month.month),
            seconds: month.watched_seconds,
          }))}
          formatValue={formatHours}
          ariaLabel={strings.profile.activity.lastSixMonths}
        />
      </div>
    </div>
  );
}
