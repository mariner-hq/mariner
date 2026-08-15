import { useEffect } from "react";
import { Link } from "@tanstack/react-router";
import {
  Activity,
  Archive,
  CopyX,
  Download,
  Film,
  FolderX,
  HardDrive,
  Import,
  Library,
  MonitorPlay,
  ScanSearch,
  Server,
  Star,
  Tv,
  Users,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { Progress } from "@/components/ui/Progress";
import { Skeleton } from "@/components/ui/Skeleton";
import { useRecentActivity } from "@/hooks/use-activity";
import { useSystemInfo } from "@/hooks/use-system-info";
import { useSystemStorage } from "@/hooks/use-system-storage";
import { formatBytes, formatRelativeTime, formatTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type SystemCountsResponse = components["schemas"]["SystemCountsResponse"];
type SystemInfoResponse = components["schemas"]["SystemInfoResponse"];
type StorageResponse = components["schemas"]["StorageResponse"];
type ActivityFeedEntryDto = components["schemas"]["ActivityFeedEntryDto"];

const TILES = [
  { to: "/admin/users", title: strings.admin.overview.users, body: strings.admin.overview.usersBody, icon: Users },
  { to: "/admin/libraries", title: strings.admin.overview.libraries, body: strings.admin.overview.librariesBody, icon: Library },
  { to: "/admin/scan", title: strings.admin.overview.scan, body: strings.admin.overview.scanBody, icon: ScanSearch },
  { to: "/admin/storage", title: strings.admin.overview.storage, body: strings.admin.overview.storageBody, icon: HardDrive },
  { to: "/admin/backups", title: strings.admin.overview.backups, body: strings.admin.overview.backupsBody, icon: Archive },
  { to: "/admin/duplicates", title: strings.admin.overview.duplicates, body: strings.admin.overview.duplicatesBody, icon: CopyX },
  { to: "/admin/import", title: strings.admin.overview.import, body: strings.admin.overview.importBody, icon: Import },
] as const;

/** Stat tiles fed by `SystemCountsResponse` — labels live under
 *  `admin.overviewReal.stat*` so the tiles never borrow unrelated namespaces. */
const STAT_TILES: { key: keyof SystemCountsResponse; label: string; icon: LucideIcon }[] = [
  { key: "libraries", label: strings.admin.overviewReal.statLibraries, icon: Library },
  { key: "items", label: strings.admin.overviewReal.statItems, icon: Film },
  { key: "shows", label: strings.admin.overviewReal.statShows, icon: Tv },
  { key: "users", label: strings.admin.overviewReal.statUsers, icon: Users },
  { key: "active_sessions", label: strings.admin.overviewReal.statSessions, icon: MonitorPlay },
  { key: "active_downloads", label: strings.admin.overviewReal.statDownloads, icon: Download },
  { key: "missing_items", label: strings.admin.overviewReal.statMissing, icon: FolderX },
  { key: "needs_review", label: strings.admin.overviewReal.statNeedsReview, icon: Star },
];

/** Server identity card — name/version/uptime/host/os/arch from the API. */
function SystemCard({ info }: { info: SystemInfoResponse }) {
  const rows = [
    { label: strings.admin.overviewReal.serverName, value: info.server_name },
    { label: strings.admin.overviewReal.version, value: info.version },
    { label: strings.admin.overviewReal.uptime, value: formatTime(info.uptime_seconds) },
    { label: strings.admin.overviewReal.host, value: info.hostname },
    { label: strings.admin.overviewReal.os, value: info.os },
    { label: strings.admin.overviewReal.architecture, value: info.arch },
  ];
  return (
    <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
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

/** Aggregate counter tiles (libraries/items/shows/users/sessions/downloads/health). */
function StatTiles({ counts }: { counts: SystemCountsResponse }) {
  return (
    <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
      {STAT_TILES.map(({ key, label, icon: Icon }) => (
        <div key={key} className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
          <span className="flex items-center gap-1.5 text-sm text-on-surface-variant">
            <Icon className="h-4 w-4 shrink-0 text-accent-sea-glass" aria-hidden="true" />
            {label}
          </span>
          <p className="mt-2 text-headline-lg font-headline-lg text-on-surface">{counts[key]}</p>
        </div>
      ))}
    </div>
  );
}

/** Storage summary — total present bytes plus the data-dir disk usage bar. */
function StorageCard({ storage }: { storage: StorageResponse }) {
  const dataDir = storage.data_dir;
  const usedPct = dataDir && dataDir.total_bytes > 0 ? (dataDir.used_bytes / dataDir.total_bytes) * 100 : 0;
  return (
    <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
      <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
        <HardDrive className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
        {strings.admin.overviewReal.storage}
      </h2>
      <p className="mt-3 text-sm text-on-surface-variant">
        {strings.admin.storageReal.presentBytes}:{" "}
        <span className="font-medium text-on-surface">{formatBytes(storage.total_present_bytes)}</span>
      </p>
      {dataDir && (
        <div className="mt-4">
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

/** The five newest feed entries — event name + relative time, straight from
 *  the API (no fabricated titles). */
function RecentActivityCard({ entries }: { entries: ActivityFeedEntryDto[] }) {
  return (
    <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
      <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
        <Activity className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
        {strings.admin.overviewReal.recentActivity}
      </h2>
      {entries.length > 0 ? (
        <ul className="mt-3 divide-y divide-outline-variant/20">
          {entries.map((entry) => (
            <li key={entry.id} className="flex items-center justify-between gap-3 py-2.5">
              <Badge variant="muted" className="max-w-64 truncate">
                {entry.event_name}
              </Badge>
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

/** Dashboard placeholder while the three queries are pending. */
function DashboardSkeleton() {
  return (
    <div className="space-y-4">
      <div className="grid gap-4 lg:grid-cols-3">
        <Skeleton className="h-64" />
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4 lg:col-span-2">
          {Array.from({ length: 8 }).map((_, index) => (
            <Skeleton key={index} className="h-24" />
          ))}
        </div>
      </div>
      <div className="grid gap-4 lg:grid-cols-2">
        <Skeleton className="h-36" />
        <Skeleton className="h-36" />
      </div>
    </div>
  );
}

/** Admin hub — live server/stat/storage/activity dashboard plus quick links
 *  into each management surface. */
export function AdminOverviewPage() {
  const info = useSystemInfo();
  const storage = useSystemStorage();
  const activity = useRecentActivity(5);
  // Destructure so the interval effect depends on the stable refetch fns, not
  // the per-render query objects (which would reset the timer on every render).
  const { refetch: refetchStorage } = storage;
  const { refetch: refetchActivity } = activity;
  const pending = info.isPending || storage.isPending || activity.isPending;
  const failed = info.isError || storage.isError || activity.isError;
  const ready = info.data !== undefined && storage.data !== undefined && activity.data !== undefined;

  // Storage and activity go stale while the page sits open — the hooks don't
  // poll (their query keys are shared with the storage/activity pages), so
  // refresh the two mutable sources at page level every 30s.
  useEffect(() => {
    const timer = window.setInterval(() => {
      void refetchStorage();
      void refetchActivity();
    }, 30_000);
    return () => window.clearInterval(timer);
  }, [refetchStorage, refetchActivity]);

  function retry() {
    void info.refetch();
    void storage.refetch();
    void activity.refetch();
  }

  return (
    <AdminPageLayout title={strings.admin.title} body={strings.admin.overview.body}>
      <div className="space-y-6">
        {pending ? (
          <DashboardSkeleton />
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

        <section className="space-y-4">
          <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.overviewReal.quickLinks}</h2>
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">
            {TILES.map(({ to, title, body, icon: Icon }) => (
              <Link
                key={to}
                to={to}
                className="group flex flex-col gap-3 rounded-xl border border-outline-variant/30 bg-surface-container p-5 transition-all duration-200 hover:-translate-y-0.5 hover:shadow-lg"
              >
                <span className="flex h-12 w-12 items-center justify-center rounded-lg bg-secondary-container text-on-secondary-container transition-colors group-hover:bg-accent-sea-glass/15 group-hover:text-accent-sea-glass">
                  <Icon className="h-6 w-6" aria-hidden="true" />
                </span>
                <span>
                  <span className="block font-medium text-on-surface">{title}</span>
                  <span className="mt-1 block text-sm text-on-surface-variant">{body}</span>
                </span>
              </Link>
            ))}
          </div>
        </section>
      </div>
    </AdminPageLayout>
  );
}
