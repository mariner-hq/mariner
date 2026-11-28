import { useEffect, useState } from "react";
import {
  Activity,
  Clapperboard,
  Download,
  Film,
  FolderSearch,
  HardDrive,
  Library,
  MonitorPlay,
  Server,
  Sparkles,
  Tv,
  Users,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Progress } from "@/components/ui/Progress";
import { eventLabel } from "@/lib/events";
import { useRecentActivity } from "@/hooks/use-activity";
import { useSystemInfo } from "@/hooks/use-system-info";
import { useSystemStorage } from "@/hooks/use-system-storage";
import { formatBytes, formatDuration, formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type SystemCountsResponse = components["schemas"]["SystemCountsResponse"];
type SystemInfoResponse = components["schemas"]["SystemInfoResponse"];
type StorageResponse = components["schemas"]["StorageResponse"];
type ActivityFeedEntryDto = components["schemas"]["ActivityFeedEntryDto"];

/** Stat tiles fed by `SystemCountsResponse` — labels live under
 *  `admin.overviewReal.stat*`. Two rows: media counts, then account/health
 *  counts (the admin's at-a-glance row). The health tiles mirror the health
 *  page's unified needs-review section: two counts — needs-review movies and
 *  needs-review TV shows. */
const STAT_TILES: {
  id: string;
  label: string;
  icon: LucideIcon;
  value: (counts: SystemCountsResponse) => number;
}[] = [
  { id: "libraries", label: strings.admin.overviewReal.statLibraries, icon: Library, value: (c) => c.libraries },
  { id: "items", label: strings.admin.overviewReal.statMediaItems, icon: Film, value: (c) => c.items },
  { id: "shows", label: strings.admin.overviewReal.statShows, icon: Tv, value: (c) => c.shows },
  { id: "movies", label: strings.admin.overviewReal.statMovies, icon: Clapperboard, value: (c) => c.movies },
  { id: "users", label: strings.admin.overviewReal.statUsers, icon: Users, value: (c) => c.users },
  { id: "active_sessions", label: strings.admin.overviewReal.statSessions, icon: MonitorPlay, value: (c) => c.active_sessions },
  { id: "active_downloads", label: strings.admin.overviewReal.statDownloads, icon: Download, value: (c) => c.active_downloads },
  {
    id: "needs_review_movies",
    label: strings.admin.overviewReal.statNeedsReviewMovies,
    icon: Clapperboard,
    value: (c) => c.needs_review_movies,
  },
  {
    id: "needs_review_shows",
    label: strings.admin.overviewReal.statNeedsReviewShows,
    icon: FolderSearch,
    value: (c) => c.needs_review_shows,
  },
];

/** Server identity card — name/version/uptime/host/os/arch from the API. The
 *  uptime ticks every second (computed from the fetch-time snapshot + wall
 *  clock) so the readout is live without polling the API. */
function SystemCard({ info }: { info: SystemInfoResponse }) {
  const [elapsed, setElapsed] = useState(0);
  useEffect(() => {
    const timer = window.setInterval(() => setElapsed((value) => value + 1), 1000);
    return () => window.clearInterval(timer);
  }, []);

  const rows = [
    { label: strings.admin.overviewReal.serverName, value: info.server_name },
    { label: strings.admin.overviewReal.version, value: info.version },
    { label: strings.admin.overviewReal.uptime, value: formatDuration(info.uptime_seconds + elapsed) },
    { label: strings.admin.overviewReal.host, value: info.hostname },
    { label: strings.admin.overviewReal.os, value: info.os },
    { label: strings.admin.overviewReal.architecture, value: info.arch },
  ];
  return (
    <section className="flex h-full flex-col rounded-xl border border-outline-variant/30 bg-surface-container p-5">
      <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
        <Server className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
        {strings.admin.overviewReal.system}
      </h2>
      <dl className="mt-4 space-y-3">
        {rows.map(({ label, value }) => (
          <div key={label} className="flex items-center justify-between gap-3 text-sm">
            <dt className="shrink-0 text-on-surface-variant">{label}</dt>
            <dd className="truncate text-right font-medium text-on-surface">{value}</dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

/** Aggregate counter tiles (two rows of four) — stretched to match the System
 *  card's height on desktop so the first block reads as one aligned row. */
function StatTiles({ counts }: { counts: SystemCountsResponse }) {
  return (
    <div className="grid h-full grid-cols-2 gap-3 auto-rows-fr sm:grid-cols-4">
      {STAT_TILES.map(({ id, label, icon: Icon, value }) => (
        <div key={id} className="flex flex-col justify-center rounded-xl border border-outline-variant/30 bg-surface-container p-4">
          <span className="flex items-center gap-1.5 text-sm text-on-surface-variant">
            <Icon className="h-4 w-4 shrink-0 text-accent-sea-glass" aria-hidden="true" />
            {label}
          </span>
          <p className="mt-2 text-headline-lg font-headline-lg text-on-surface">{value(counts)}</p>
        </div>
      ))}
    </div>
  );
}

/** Storage summary — media bytes by library type plus the data-dir disk bar.
 *  The media total and the per-type lines come from `storage.libraries`; the
 *  disk bar is the data directory (the number the storage page reports). */
function StorageCard({ storage }: { storage: StorageResponse }) {
  const dataDir = storage.data_dir;
  const usedPct = dataDir && dataDir.total_bytes > 0 ? (dataDir.used_bytes / dataDir.total_bytes) * 100 : 0;

  // Group present bytes by library type (movie / tv / everything else), so
  // the overview shows the same per-library numbers as the Storage page.
  const byType = new Map<string, number>();
  for (const library of storage.libraries) {
    byType.set(library.library_type, (byType.get(library.library_type) ?? 0) + library.present_bytes);
  }
  const typeRows: { label: string; bytes: number }[] = [];
  const movieBytes = byType.get("movie") ?? 0;
  const tvBytes = byType.get("tv") ?? 0;
  if (movieBytes > 0) typeRows.push({ label: strings.admin.overviewReal.statMovies, bytes: movieBytes });
  if (tvBytes > 0) typeRows.push({ label: strings.admin.overviewReal.statShows, bytes: tvBytes });
  const otherBytes = (byType.get("music") ?? 0) + (byType.get("other") ?? 0);
  if (otherBytes > 0) typeRows.push({ label: strings.libraryTypes.other, bytes: otherBytes });

  return (
    <section className="flex h-full flex-col rounded-xl border border-outline-variant/30 bg-surface-container p-5">
      <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
        <HardDrive className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
        {strings.admin.overviewReal.storage}
      </h2>

      <p className="mt-3 text-sm text-on-surface-variant">
        {strings.admin.overviewReal.mediaLibrary}:{" "}
        <span className="font-medium text-on-surface">{formatBytes(storage.total_present_bytes)}</span>
      </p>

      {typeRows.length > 0 && (
        <ul className="mt-3 space-y-1.5 border-t border-outline-variant/20 pt-3">
          {typeRows.map(({ label, bytes }) => (
            <li key={label} className="flex items-center justify-between gap-3 text-sm">
              <span className="text-on-surface-variant">{label}</span>
              <span className="text-numeral-data text-on-surface">{formatBytes(bytes)}</span>
            </li>
          ))}
        </ul>
      )}

      {dataDir && (
        <div className="mt-auto pt-4">
          <Progress value={usedPct} variant={usedPct > 90 ? "destructive" : "accent"} className="h-2.5" />
          <div className="mt-2 flex items-center justify-between text-sm text-on-surface-variant">
            <span>{strings.admin.storageReal.usedLabel(formatBytes(dataDir.used_bytes))}</span>
            <span>{strings.admin.storageReal.freeLabel(formatBytes(dataDir.free_bytes))}</span>
          </div>
        </div>
      )}
    </section>
  );
}

/** The five newest feed entries — human-readable event label + relative time. */
function RecentActivityCard({ entries }: { entries: ActivityFeedEntryDto[] }) {
  return (
    <section className="flex h-full flex-col rounded-xl border border-outline-variant/30 bg-surface-container p-5">
      <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
        <Activity className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
        {strings.admin.overviewReal.recentActivity}
      </h2>
      {entries.length > 0 ? (
        <ul className="mt-3 flex-1 divide-y divide-outline-variant/20">
          {entries.map((entry) => (
            <li key={entry.id} className="flex items-center justify-between gap-3 py-2.5">
              <span className="flex min-w-0 items-center gap-2">
                <Sparkles className="h-3.5 w-3.5 shrink-0 text-accent-sea-glass/60" aria-hidden="true" />
                <span className="truncate text-sm text-on-surface">{eventLabel(entry.event_name)}</span>
              </span>
              <span className="shrink-0 text-label-md text-on-surface-variant/70">{formatRelativeTime(entry.created_at)}</span>
            </li>
          ))}
        </ul>
      ) : (
        <p className="mt-3 text-sm text-on-surface-variant">{strings.admin.overviewReal.noActivity}</p>
      )}
    </section>
  );
}

/** Admin hub — live server/stat/storage/activity dashboard. */
export function AdminOverviewPage() {
  const info = useSystemInfo();
  // Storage and activity go stale while the page sits open — refetch them
  // every 30s via TanStack Query's visibility-aware interval: it pauses
  // while the tab is unfocused (refetchIntervalInBackground: false) and a
  // focus event refetches immediately. The interval stays on this page's
  // calls: the hooks' query keys are shared with the storage/activity pages,
  // which must not pick up a background poll of their own.
  const storage = useSystemStorage({ refetchInterval: 30_000 });
  const activity = useRecentActivity(5, { refetchInterval: 30_000 });
  const pending = info.isPending || storage.isPending || activity.isPending;
  const failed = info.isError || storage.isError || activity.isError;
  const ready = info.data !== undefined && storage.data !== undefined && activity.data !== undefined;

  function retry() {
    void info.refetch();
    void storage.refetch();
    void activity.refetch();
  }

  return (
    <AdminPageLayout title={strings.admin.title} body={strings.admin.overview.body}>
      <div className="space-y-6">
        {pending ? (
          <PageSkeleton shape="dashboard" />
        ) : failed || !ready ? (
          <ErrorState
            className="min-h-0"
            title={strings.error.generic}
            action={
              <Button variant="outline" onClick={retry}>
                {strings.error.retry}
              </Button>
            }
          />
        ) : (
          <>
            <div className="grid gap-4 lg:grid-cols-3">
              <SystemCard info={info.data} />
              <div className="lg:col-span-2">
                <StatTiles counts={info.data.counts} />
              </div>
            </div>
            <div className="grid gap-4 lg:grid-cols-2">
              <StorageCard storage={storage.data} />
              <RecentActivityCard entries={activity.data} />
            </div>
          </>
        )}
      </div>
    </AdminPageLayout>
  );
}
