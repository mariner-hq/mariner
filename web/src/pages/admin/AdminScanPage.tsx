import { AlertCircle, CalendarClock, Loader2, Play, Trash2 } from "lucide-react";
import { useState } from "react";
import { useSearch } from "@tanstack/react-router";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Select } from "@/components/ui/Select";
import { Switch } from "@/components/ui/Switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { useLibrarySchedules, useDeleteSchedule, useUpsertSchedule } from "@/hooks/use-library-schedules";
import { useLibraries } from "@/hooks/use-libraries";
import { isBackgroundProcessing, useScanProgress, useStartScan } from "@/hooks/use-scan";
import { useTrickplayStatus } from "@/hooks/use-trickplay-status";
import { isApiError } from "@/lib/api";
import { formatDate } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];
type ScanScheduleResponse = components["schemas"]["ScanScheduleResponse"];

/** The schedule dialog's frequency vocabulary — the select options and the
 *  row label share it, so they can never drift. */
const INTERVAL_OPTIONS = [
  { value: "15", label: strings.admin.schedules.minutes15 },
  { value: "60", label: strings.admin.schedules.hour1 },
  { value: "360", label: strings.admin.schedules.hours6 },
  { value: "1440", label: strings.admin.schedules.daily },
] as const;

/** Default interval for a brand-new schedule (daily). */
const DEFAULT_INTERVAL_MINUTES = 1440;

/** Scan overview — per-library status as a plain table, one-click scan
 *  triggers, and a schedule editor. Live progress comes from the same SSE
 *  pipeline as the library cards. */
export function AdminScanPage() {
  const { data: libraries = [], isPending, isError, refetch } = useLibraries({
    // Same polling rule as the cards: keep the API fresh while any walk or
    // background run is active (server authority, Step 9).
    refetchInterval: (query) =>
      query.state.data?.some(
        (l) =>
          l.scan_status === "scanning" ||
          l.enrichment_status === "running" ||
          l.probe_status === "running",
      )
        ? 3000
        : false,
  });
  const {
    data: schedules = [],
    isError: schedulesError,
    refetch: refetchSchedules,
  } = useLibrarySchedules();
  // Deep link from the Libraries page's per-library Schedule button:
  // /admin/scan?library={id}&schedule=1 auto-opens that library's schedule
  // dialog on mount (validated by adminScanRoute).
  const search = useSearch({ from: "/auth-guard/shell/admin/scan" });
  const [scheduleLibraryId, setScheduleLibraryId] = useState<string | null>(() => {
    if (search.schedule && search.library) {
      return search.library;
    }
    return null;
  });

  const scheduleFor = (libraryId: string) => schedules.find((schedule) => schedule.library_id === libraryId);

  return (
    <AdminPageLayout title={strings.admin.scan.title} body={strings.admin.overview.scanBody}>
      {isPending ? (
        <PageSkeleton shape="table" />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : libraries.length === 0 ? (
        <EmptyState title={strings.admin.libraries.emptyTitle} body={strings.admin.libraries.emptyBody} />
      ) : (
        <>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>{strings.admin.nav.libraries}</TableHead>
                <TableHead>{strings.admin.scan.status}</TableHead>
                <TableHead>{strings.admin.schedules.title}</TableHead>
                <TableHead className="text-right">{strings.admin.scan.actions}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {libraries.map((library) => (
                <ScanRow
                  key={library.id}
                  library={library}
                  schedule={scheduleFor(library.id)}
                  onOpenSchedule={() => setScheduleLibraryId(library.id)}
                />
              ))}
            </TableBody>
          </Table>
          {schedulesError && (
            <p className="mt-3 flex items-center gap-1.5 text-xs text-error">
              <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span className="flex items-center gap-2">
                {strings.common.unknownError}
                <Button variant="ghost" size="sm" onClick={() => void refetchSchedules()}>
                  {strings.error.retry}
                </Button>
              </span>
            </p>
          )}
        </>
      )}

      {scheduleLibraryId !== null && (
        <ScheduleDialog
          libraryId={scheduleLibraryId}
          libraryName={libraries.find((library) => library.id === scheduleLibraryId)?.name ?? ""}
          schedule={scheduleFor(scheduleLibraryId)}
          onClose={() => setScheduleLibraryId(null)}
        />
      )}
    </AdminPageLayout>
  );
}

function ScanRow({
  library,
  schedule,
  onOpenSchedule,
}: {
  library: LibraryResponse;
  schedule: ScanScheduleResponse | undefined;
  onOpenSchedule: () => void;
}) {
  const startScan = useStartScan();
  const ticker = useScanProgress(library.id);
  // Poll the trickplay pool only while this library has a run active (or the
  // pool still has queued work) — the same predicate the page uses for the
  // libraries list, so idle rows don't hit the endpoint every 10s.
  const trickplay = useTrickplayStatus(
    library.id,
    library.scan_status === "scanning" ||
      library.enrichment_status === "running" ||
      library.probe_status === "running",
  );
  const [error, setError] = useState<string | null>(null);

  const scanning = library.scan_status === "scanning" || ticker?.phase === "walk";
  const processing =
    library.enrichment_status === "running" || library.probe_status === "running";
  // Same rule as the card (Step 9): walk + API background phase + ticker-
  // reported background work (trickplay included via the ticker). The server
  // 409 (rendered below via onError) is the backstop for the sub-second
  // cold-mount window. NB: `ticker` is undefined on a fresh mount.
  const disabled = scanning || processing || isBackgroundProcessing(ticker ?? {});

  // Trickplay has no persisted per-library status — the pool snapshot is the
  // only source; the chip shows only while items are still queued.
  const trickplayStatus = trickplay.data;

  return (
    <TableRow>
      <TableCell>
        <span className="block font-medium text-on-surface">{library.name}</span>
        <span className="block text-xs text-on-surface-variant">{strings.admin.itemsCount(library.item_count)}</span>
      </TableCell>
      <TableCell>
        <div className="space-y-1">
          {scanning || processing ? (
            <Badge variant="accent" className="gap-1">
              <Loader2 className="h-3 w-3 animate-spin" aria-hidden="true" />
              {strings.admin.scan.scanning}
            </Badge>
          ) : library.last_scan_at != null ? (
            <span className="text-sm text-on-surface-variant">{strings.admin.scan.lastComplete}</span>
          ) : (
            <span className="text-sm text-on-surface-variant">{strings.admin.libraries.neverScanned}</span>
          )}
          {trickplayStatus !== undefined && trickplayStatus.queue_depth > 0 && (
            <Badge variant="accent" className="gap-1">
              <Loader2 className="h-3 w-3 animate-spin" aria-hidden="true" />
              {strings.scan.bgTrickplay(
                trickplayStatus.generated,
                trickplayStatus.generated + trickplayStatus.queue_depth,
              )}
            </Badge>
          )}
        </div>
      </TableCell>
      <TableCell>
        <span className="text-sm text-on-surface-variant">
          {schedule
            ? strings.admin.schedules.everyLabel(intervalLabel(schedule.interval_minutes))
            : strings.admin.schedules.never}
        </span>
      </TableCell>
      <TableCell className="text-right">
        <div className="flex items-center justify-end gap-2">
          {error && (
            <span role="alert" className="mr-auto flex items-center gap-1.5 text-xs text-error">
              <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              {error}
            </span>
          )}
          <Button variant="ghost" size="sm" className="gap-1.5" onClick={onOpenSchedule}>
            <CalendarClock className="h-3.5 w-3.5" aria-hidden="true" />
            {strings.admin.schedules.title}
          </Button>
          <Button
            variant="outline"
            size="sm"
            disabled={disabled}
            className="gap-1.5"
            onClick={() => {
              setError(null);
              startScan.mutate(library.id, {
                onError: (err) => setError(isApiError(err) ? err.message : strings.common.unknownError),
              });
            }}
          >
            <Play className="h-3.5 w-3.5" aria-hidden="true" />
            {disabled ? strings.admin.scan.scanning : strings.admin.scan.runNow}
          </Button>
        </div>
      </TableCell>
    </TableRow>
  );
}

/** Schedule editor for one library: interval presets + enabled switch.
 *  Save replaces the schedule (PUT); Remove deletes it when one exists.
 *  Footer order: destructive on the left, cancel + primary on the right. */
function ScheduleDialog({
  libraryId,
  libraryName,
  schedule,
  onClose,
}: {
  libraryId: string;
  libraryName: string;
  schedule: ScanScheduleResponse | undefined;
  onClose: () => void;
}) {
  const upsert = useUpsertSchedule();
  const remove = useDeleteSchedule();
  const [intervalMinutes, setIntervalMinutes] = useState(String(schedule?.interval_minutes ?? DEFAULT_INTERVAL_MINUTES));
  const [enabled, setEnabled] = useState(schedule?.enabled ?? true);
  const [error, setError] = useState<string | null>(null);

  function save() {
    setError(null);
    upsert.mutate(
      { libraryId, body: { interval_minutes: Number(intervalMinutes), enabled } },
      {
        onSuccess: onClose,
        onError: (err) => setError(isApiError(err) ? err.message : strings.common.unknownError),
      },
    );
  }

  function removeSchedule() {
    setError(null);
    remove.mutate(libraryId, {
      onSuccess: onClose,
      onError: (err) => setError(isApiError(err) ? err.message : strings.common.unknownError),
    });
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      className="max-w-lg"
      title={libraryName ? `${strings.admin.schedules.title} — ${libraryName}` : strings.admin.schedules.title}
    >
      <div className="space-y-5">
        <div className="flex items-center justify-between gap-4">
          <span className="text-sm font-medium text-on-surface">{strings.admin.schedules.every}</span>
          <Select
            aria-label={strings.admin.schedules.every}
            value={intervalMinutes}
            onChange={(event) => setIntervalMinutes(event.target.value)}
            options={INTERVAL_OPTIONS}
            className="w-40"
          />
        </div>
        <div className="flex items-center justify-between gap-4">
          <span className="text-sm font-medium text-on-surface">{strings.admin.schedules.enabled}</span>
          <Switch checked={enabled} onCheckedChange={setEnabled} label={strings.admin.schedules.enabled} />
        </div>

        {schedule && (schedule.next_run_at != null || schedule.last_run_at != null) && (
          <dl className="space-y-1.5 rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3 text-xs text-on-surface-variant">
            {schedule.next_run_at != null && (
              <div className="flex justify-between gap-3">
                <dt>{strings.admin.schedules.nextRun}</dt>
                <dd className="text-on-surface">{formatDate(schedule.next_run_at)}</dd>
              </div>
            )}
            {schedule.last_run_at != null && (
              <div className="flex justify-between gap-3">
                <dt>{strings.admin.schedules.lastRun}</dt>
                <dd className="text-on-surface">{formatDate(schedule.last_run_at)}</dd>
              </div>
            )}
          </dl>
        )}

        {error && (
          <p role="alert" className="flex items-center gap-1.5 text-xs text-error">
            <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            {error}
          </p>
        )}

        <div className="flex items-center justify-between gap-3 border-t border-outline-variant/30 pt-4">
          {schedule ? (
            <Button variant="destructive" size="sm" className="gap-1.5" onClick={removeSchedule} disabled={remove.isPending}>
              <Trash2 className="h-4 w-4" aria-hidden="true" />
              {strings.admin.schedules.remove}
            </Button>
          ) : (
            <span />
          )}
          <div className="flex items-center gap-2">
            <Button variant="outline" onClick={onClose}>
              {strings.common.cancel}
            </Button>
            <Button variant="accent" onClick={save} disabled={upsert.isPending}>
              {strings.admin.schedules.save}
            </Button>
          </div>
        </div>
      </div>
    </Dialog>
  );
}

/** Human label for an interval value — the presets have copy; anything else
 *  (the server accepts any value ≥ 15) shows the raw number. */
function intervalLabel(minutes: number): string {
  switch (minutes) {
    case 15:
      return strings.admin.schedules.minutes15;
    case 60:
      return strings.admin.schedules.hour1;
    case 360:
      return strings.admin.schedules.hours6;
    case 1440:
      return strings.admin.schedules.daily;
    default:
      return String(minutes);
  }
}
