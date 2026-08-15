import { AlertCircle, CalendarClock, HardDrive, Loader2, Play } from "lucide-react";
import { useState } from "react";
import { useSearch } from "@tanstack/react-router";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { Select } from "@/components/ui/Select";
import { Switch } from "@/components/ui/Switch";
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

/** Scan overview — per-library status, one-click scan triggers, a schedule
 *  editor, and a trickplay pool chip. Live progress comes from the same SSE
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
        <LoadingState label={strings.common.loading} />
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
        <div className="rounded-xl border border-dashed border-outline-variant px-6 py-12 text-center">
          <HardDrive className="mx-auto h-8 w-8 text-on-surface-variant" aria-hidden="true" />
          <p className="mt-2 text-body-md text-on-surface-variant">
            {strings.admin.libraries.emptyBody}
          </p>
        </div>
      ) : (
        <>
          <ul className="divide-y divide-outline-variant/30 rounded-xl border border-outline-variant/30 bg-surface-container">
            {libraries.map((library) => (
              <ScanRow
                key={library.id}
                library={library}
                schedule={scheduleFor(library.id)}
                onOpenSchedule={() => setScheduleLibraryId(library.id)}
              />
            ))}
          </ul>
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
  const trickplay = useTrickplayStatus(library.id);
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
    <li className="flex items-center justify-between gap-4 px-5 py-4">
      <div className="min-w-0">
        <p className="truncate text-sm font-medium text-on-surface">{library.name}</p>
        <p className="text-xs text-on-surface-variant">
          {scanning || processing
            ? strings.admin.scan.scanning
            : library.last_scan_at != null
              ? strings.admin.scan.lastComplete
              : strings.admin.libraries.neverScanned}
        </p>
        <p className="mt-1 text-xs text-on-surface-variant">
          {schedule
            ? strings.admin.schedules.everyLabel(intervalLabel(schedule.interval_minutes))
            : strings.admin.schedules.never}
        </p>
        {trickplayStatus !== undefined && trickplayStatus.queue_depth > 0 && (
          <Badge variant="accent" className="mt-1 gap-1">
            <Loader2 className="h-3 w-3 animate-spin" aria-hidden="true" />
            {strings.scan.bgTrickplay(
              trickplayStatus.generated,
              trickplayStatus.generated + trickplayStatus.queue_depth,
            )}
          </Badge>
        )}
        {error && (
          <p role="alert" className="mt-1 flex items-center gap-1.5 text-xs text-error">
            <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            {error}
          </p>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-2">
        <Button variant="ghost" size="sm" className="gap-1.5" onClick={onOpenSchedule}>
          <CalendarClock className="h-3.5 w-3.5" aria-hidden="true" />
          {strings.admin.schedules.title}
        </Button>
        <Button
          variant="ghost"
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
    </li>
  );
}

/** Schedule editor for one library: interval presets + enabled switch.
 *  Save replaces the schedule (PUT); Remove deletes it when one exists. */
function ScheduleDialog({
  libraryId,
  schedule,
  onClose,
}: {
  libraryId: string;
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
      title={strings.admin.schedules.title}
    >
      <div className="space-y-4">
        <div className="flex items-center justify-between gap-3">
          <span className="text-sm font-medium text-on-surface">{strings.admin.schedules.every}</span>
          <Select
            aria-label={strings.admin.schedules.every}
            value={intervalMinutes}
            onChange={(event) => setIntervalMinutes(event.target.value)}
            options={INTERVAL_OPTIONS}
          />
        </div>
        <div className="flex items-center justify-between gap-3">
          <span className="text-sm font-medium text-on-surface">{strings.admin.schedules.enabled}</span>
          <Switch checked={enabled} onCheckedChange={setEnabled} label={strings.admin.schedules.enabled} />
        </div>
        {schedule && (
          <dl className="space-y-1 text-xs text-on-surface-variant">
            {schedule.next_run_at != null && (
              <div className="flex justify-between gap-3">
                <dt>{strings.admin.schedules.nextRun}</dt>
                <dd>{formatDate(schedule.next_run_at)}</dd>
              </div>
            )}
            {schedule.last_run_at != null && (
              <div className="flex justify-between gap-3">
                <dt>{strings.admin.schedules.lastRun}</dt>
                <dd>{formatDate(schedule.last_run_at)}</dd>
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
        <div className="flex justify-end gap-3">
          {schedule && (
            <Button variant="destructive" onClick={removeSchedule} disabled={remove.isPending}>
              {strings.admin.schedules.remove}
            </Button>
          )}
          <Button variant="ghost" onClick={onClose}>
            {strings.common.cancel}
          </Button>
          <Button variant="accent" onClick={save} disabled={upsert.isPending}>
            {strings.admin.schedules.save}
          </Button>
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
