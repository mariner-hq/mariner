import { useState } from "react";
import { AlertCircle, CalendarClock, Loader2, Play } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { TableCell, TableRow } from "@/components/ui/Table";
import { useStartScan, useScanProgress } from "@/hooks/use-scan";
import { isBackgroundProcessing } from "@/hooks/scan-state";
import { useTrickplayStatus } from "@/hooks/use-trickplay-status";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { intervalLabel } from "@/pages/admin/scan/schedule-options";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];
type ScanScheduleResponse = components["schemas"]["ScanScheduleResponse"];

/** One library's scan row: status badge (live SSE ticker), schedule summary,
 *  and Run Now / Schedule actions. */
export function ScanRow({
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
