import { Progress } from "@/components/ui/progress";
import type { UserSettings } from "@/hooks/use-admin-users";
import { strings } from "@/lib/strings";

export interface StatsTabProps {
  stats: UserSettings["stats"];
}

/** Watch-stats tab — weekly/today totals, titles, streak, progress bar. */
export function StatsTab({ stats }: StatsTabProps) {
  return (
    <section aria-label={strings.admin.users.watchStats}>
      <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.users.statsTitle}</h2>
      <div className="mt-4 grid grid-cols-2 gap-4 sm:grid-cols-4">
        {[
          { label: strings.admin.users.hoursThisWeek, value: strings.admin.users.hours(stats.hoursThisWeek) },
          { label: strings.admin.users.hoursToday, value: strings.admin.users.hours(stats.hoursToday) },
          { label: strings.admin.users.titlesWatched, value: String(stats.titlesWatched) },
          { label: strings.admin.users.dayStreak, value: strings.admin.users.days(stats.dayStreak) },
        ].map((stat) => (
          <div key={stat.label} className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
            <p className="text-label-md uppercase tracking-wider text-on-surface-variant">{stat.label}</p>
            <p className="mt-1 text-headline-md font-headline-md text-on-surface">{stat.value}</p>
          </div>
        ))}
      </div>
      <div className="mt-6">
        <p className="text-label-md uppercase tracking-wider text-on-surface-variant">{strings.admin.users.weekProgress}</p>
        <Progress value={Math.min(100, (stats.hoursThisWeek / 14) * 100)} className="mt-2 h-2" />
      </div>
    </section>
  );
}
