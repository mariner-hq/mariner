import { Link } from "@tanstack/react-router";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { WatchBarChart } from "@/components/charts/WatchBarChart";
import { useUserStats } from "@/hooks/use-user-stats";
import { strings } from "@/lib/strings";

export interface StatsTabProps {
  userId: string;
}

/** Short month label from a "YYYY-MM" month key ("2026-07" → "Jul"), via
 *  Intl per the `formatDate` convention. Unparsable server values fall back
 *  to the raw key. */
function monthLabel(month: string, locale = "en"): string {
  const [year, monthIndex] = month.split("-").map(Number);
  if (!year || !monthIndex || monthIndex < 1 || monthIndex > 12) return month;
  return new Intl.DateTimeFormat(locale, { month: "short" }).format(new Date(year, monthIndex - 1, 1));
}

/** Watch-stats tab — lifetime totals, completion, a monthly chart, a
 *  per-library breakdown, and the most-watched titles, all from the backend's
 *  `GET /users/{id}/stats`. */
export function StatsTab({ userId }: StatsTabProps) {
  const { data: stats, isPending, isError, refetch } = useUserStats(userId);

  if (isPending) {
    return <PageSkeleton shape="list" />;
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

  const hours = (seconds: number) => strings.admin.users.hours(Math.round(seconds / 3600));
  const started = stats.total_completed_items + stats.in_progress_items;
  const completion = started === 0 ? 0 : Math.round((stats.total_completed_items / started) * 100);

  const tiles = [
    { label: strings.admin.users.statsTotalWatched, value: hours(stats.total_watched_seconds) },
    { label: strings.admin.users.statsTitlesWatched, value: String(stats.total_completed_items) },
    { label: strings.admin.users.statsInProgress, value: String(stats.in_progress_items) },
    { label: strings.admin.users.statsCompletion, value: `${completion}%` },
  ];

  const chartData = stats.monthly.map((entry) => ({
    key: entry.month,
    label: monthLabel(entry.month),
    seconds: entry.watched_seconds,
  }));

  const empty =
    stats.total_completed_items === 0 &&
    stats.total_watched_seconds === 0 &&
    stats.in_progress_items === 0;

  return (
    <section aria-label={strings.admin.users.watchStats} className="space-y-8">
      <h2 className="text-headline-md font-headline-md text-on-surface">
        {strings.admin.users.statsTitle}
      </h2>

      {empty ? (
        <p className="text-sm text-on-surface-variant">{strings.admin.users.statsEmpty}</p>
      ) : (
        <>
          <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
            {tiles.map((stat) => (
              <div
                key={stat.label}
                className="rounded-xl border border-outline-variant/30 bg-surface-container p-4"
              >
                <p className="text-label-md uppercase tracking-wider text-on-surface-variant">
                  {stat.label}
                </p>
                <p className="mt-1 text-headline-md font-headline-md text-on-surface">
                  {stat.value}
                </p>
              </div>
            ))}
          </div>

          <div>
            <p className="text-label-md uppercase tracking-wider text-on-surface-variant">
              {strings.admin.users.statsMonthly}
            </p>
            <div className="mt-3">
              <WatchBarChart
                data={chartData}
                formatValue={hours}
                ariaLabel={strings.admin.users.statsMonthly}
              />
            </div>
          </div>

          {stats.library_breakdown.length > 0 && (
            <div>
              <p className="text-label-md uppercase tracking-wider text-on-surface-variant">
                {strings.admin.users.statsByLibrary}
              </p>
              <ul className="mt-3 space-y-2">
                {stats.library_breakdown.map((library) => (
                  <li
                    key={library.library_id}
                    className="flex items-center justify-between gap-3 rounded-lg border border-outline-variant/30 px-3 py-2"
                  >
                    <span className="min-w-0 truncate text-sm text-on-surface">
                      {library.library_name}
                    </span>
                    <span className="shrink-0 text-xs text-on-surface-variant">
                      {hours(library.watched_seconds)} · {library.completed_items}{" "}
                      {strings.admin.users.statsTitlesWatched.toLowerCase()}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          )}

          {stats.top_titles.length > 0 && (
            <div>
              <p className="text-label-md uppercase tracking-wider text-on-surface-variant">
                {strings.admin.users.statsTopTitles}
              </p>
              <div className="mt-3 grid grid-cols-3 gap-3 sm:grid-cols-6">
                {stats.top_titles.map((title) => (
                  <Link
                    key={title.media_item_id}
                    to="/item/$id"
                    params={{ id: title.media_item_id }}
                    className="group block"
                  >
                    <div className="aspect-[2/3] w-full overflow-hidden rounded-lg border border-outline-variant/30 bg-surface-container">
                      {title.poster_url ? (
                        <img
                          src={title.poster_url}
                          alt=""
                          loading="lazy"
                          className="h-full w-full object-cover transition-transform group-hover:scale-105"
                        />
                      ) : (
                        <div className="flex h-full w-full items-center justify-center p-2 text-center text-xs text-on-surface-variant">
                          {title.title}
                        </div>
                      )}
                    </div>
                    <p className="mt-1 truncate text-xs text-on-surface">{title.title}</p>
                    <p className="truncate text-[11px] text-on-surface-variant">
                      {hours(title.watched_seconds)}
                    </p>
                  </Link>
                ))}
              </div>
            </div>
          )}
        </>
      )}
    </section>
  );
}
