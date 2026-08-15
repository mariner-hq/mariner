import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { Progress } from "@/components/ui/Progress";
import { useUserStats } from "@/hooks/use-user-stats";
import { strings } from "@/lib/strings";

export interface StatsTabProps {
  userId: string;
}

/** Short month label from a "YYYY-MM" month key ("2026-07" → "Jul"), via
 *  Intl per ADR-033 §6 — locale default matches the `formatDate` convention.
 *  Unparsable server values fall back to the raw key. */
function monthLabel(month: string, locale = "en"): string {
  const [year, monthIndex] = month.split("-").map(Number);
  if (!year || !monthIndex || monthIndex < 1 || monthIndex > 12) return month;
  return new Intl.DateTimeFormat(locale, { month: "short" }).format(new Date(year, monthIndex - 1, 1));
}

/** Watch-stats tab — lifetime totals + a monthly bar list (MAR-025 playback
 *  state, aggregated by the backend's `GET /users/{id}/stats`). */
export function StatsTab({ userId }: StatsTabProps) {
  const { data: stats, isPending, isError, refetch } = useUserStats(userId);

  if (isPending) {
    return <LoadingState label={strings.common.loading} />;
  }

  if (isError) {
    return (
      <ErrorState
        title={strings.error.generic}
        action={
          <Button variant="outline" onClick={() => void refetch()}>
            {strings.error.retry}
          </Button>
        }
      />
    );
  }

  const maxMonthly = Math.max(1, ...stats.monthly.map((entry) => entry.watched_seconds));

  return (
    <section aria-label={strings.admin.users.watchStats}>
      <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.users.statsTitle}</h2>
      <div className="mt-4 grid grid-cols-2 gap-4">
        {[
          { label: strings.admin.users.statsTotalWatched, value: strings.admin.users.hours(Math.round(stats.total_watched_seconds / 3600)) },
          { label: strings.admin.users.statsTitlesWatched, value: String(stats.total_completed_items) },
        ].map((stat) => (
          <div key={stat.label} className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
            <p className="text-label-md uppercase tracking-wider text-on-surface-variant">{stat.label}</p>
            <p className="mt-1 text-headline-md font-headline-md text-on-surface">{stat.value}</p>
          </div>
        ))}
      </div>
      <div className="mt-6">
        <p className="text-label-md uppercase tracking-wider text-on-surface-variant">{strings.admin.users.statsMonthly}</p>
        <ul className="mt-3 space-y-2">
          {stats.monthly.map((entry) => (
            <li key={entry.month} className="flex items-center gap-3">
              <span className="w-10 text-xs text-on-surface-variant">{monthLabel(entry.month)}</span>
              <Progress value={(entry.watched_seconds / maxMonthly) * 100} className="h-2 flex-1" />
              <span className="w-14 text-right text-xs text-on-surface-variant">
                {strings.admin.users.hours(Math.round(entry.watched_seconds / 3600))}
              </span>
            </li>
          ))}
        </ul>
      </div>
    </section>
  );
}
