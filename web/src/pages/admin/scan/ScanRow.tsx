import { useState } from "react";
import { AlertCircle, CalendarClock, Image, Loader2, Play } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { TableCell, TableRow } from "@/components/ui/Table";
import { useStartScan, useScanProgress } from "@/hooks/use-scan";
import {
  isBackgroundProcessing,
  isShowFirstRun,
  phasesElapsed,
  type ScanProgressState,
} from "@/hooks/scan-state";
import { useGenerateTrickplay } from "@/hooks/use-trickplay-generate";
import { useTrickplayStatus } from "@/hooks/use-trickplay-status";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { intervalLabel } from "@/pages/admin/scan/schedule-options";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];
type ScanScheduleResponse = components["schemas"]["ScanScheduleResponse"];

/** One library's scan row: live per-phase status (counters from the SSE
 *  ticker refined by the API status), schedule summary, and Run Now / Schedule
 *  actions. */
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
  const generateTrickplay = useGenerateTrickplay(library.id);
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
  // The last generate-pass report, rendered inline until the next action —
  // the status chip (below) tracks the queue to done once it starts moving.
  const [report, setReport] = useState<components["schemas"]["TrickplayGenerateResponse"] | null>(null);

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
        <ScanStatusCell
          library={library}
          ticker={ticker}
          scanning={scanning}
          trickplayStatus={trickplayStatus}
        />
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
          {report && (
            <span className="mr-auto text-xs text-on-surface-variant">
              {report.total_pending === 0
                ? strings.admin.scan.thumbnailsUpToDate
                : strings.admin.scan.thumbnailsQueued(report.enqueued, report.dropped, report.total_pending)}
            </span>
          )}
          {library.trickplay_enabled && (
            <Button
              variant="ghost"
              size="sm"
              disabled={generateTrickplay.isPending}
              className="gap-1.5"
              onClick={() => {
                setError(null);
                setReport(null);
                generateTrickplay.mutate(undefined, {
                  onError: (err) =>
                    setError(isApiError(err) ? err.message : strings.common.unknownError),
                  onSuccess: (r) => setReport(r),
                });
              }}
            >
              {generateTrickplay.isPending ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
              ) : (
                <Image className="h-3.5 w-3.5" aria-hidden="true" />
              )}
              {strings.admin.scan.generateThumbnails}
            </Button>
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

/** The status cell: a walk spinner while scanning, then live per-phase
 *  progress lines (enrichment / probe / trickplay with counters + honest
 *  elapsed) rather than an opaque spinner. Trickplay comes from the polled
 *  pool snapshot; enrichment/probe counters from the SSE ticker refined by the
 *  API status. Falls back to the terminal "last complete" once all is done. */
function ScanStatusCell({
  library,
  ticker,
  scanning,
  trickplayStatus,
}: {
  library: LibraryResponse;
  ticker: ScanProgressState | undefined;
  scanning: boolean;
  trickplayStatus: components["schemas"]["TrickplayStatusResponse"] | undefined;
}) {
  const enrichDone = ticker?.enrichDone ?? library.enrichment_done;
  const enrichTotal = ticker?.enrichTotal ?? library.enrichment_total;
  const enrichFailed = ticker?.enrichFailed ?? library.enrichment_failed;
  const probeDone = ticker?.probeDone ?? library.probe_done;
  const probeTotal = ticker?.probeTotal ?? library.probe_total;
  const { enrichElapsed, probeElapsed, trickplayElapsed } = phasesElapsed(ticker ?? {});

  // Don't show misleading "0 processed" before the first SSE tick. A
  // show-first (TV) run reports the episodes-written count instead of item
  // counters (D7).
  const enrichEpisodesWritten = ticker?.enrichEpisodesWritten;
  const showFirstRun = isShowFirstRun(ticker ?? {});
  const hasLiveEnrichment = ticker?.enrichTotal !== undefined || showFirstRun;
  const hasLiveProbe = ticker?.probeTotal !== undefined;

  const enrichRunning = library.enrichment_status === "running";
  const probeRunning = library.probe_status === "running";
  const trickplayQueued = (trickplayStatus?.queue_depth ?? 0) > 0;
  const hasActivePool = enrichRunning || probeRunning || trickplayQueued;
  const trickplayDone = trickplayStatus?.generated ?? ticker?.trickplayDone ?? 0;
  const trickplayTotal = (trickplayStatus?.generated ?? 0) + (trickplayStatus?.queue_depth ?? 0);

  // Completed-run summary (persisted final counters) — movies report item
  // counts, show-first (TV) runs report episodes written (D7).
  const completedEnrichment =
    library.enrichment_status === "done" &&
    (library.enrichment_done > 0 ||
      library.enrichment_failed > 0 ||
      library.enrichment_episodes_written > 0)
      ? library.enrichment_episodes_written > 0 && library.enrichment_done === 0
        ? strings.scan.bgEpisodesComplete(library.enrichment_episodes_written)
        : strings.scan.bgMetadata(library.enrichment_done, library.enrichment_total, library.enrichment_failed)
      : null;

  return (
    <div className="space-y-1 text-xs text-on-surface-variant">
      {scanning ? (
        <span className="inline-flex items-center gap-1 font-medium text-accent-sea-glass">
          <Loader2 className="h-3 w-3 animate-spin" aria-hidden="true" />
          {strings.admin.scan.scanning}
        </span>
      ) : hasActivePool ? (
        <>
          {enrichRunning && (
            <span className="inline-flex items-center gap-1">
              <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" aria-hidden="true" />
              {hasLiveEnrichment
                ? showFirstRun
                  ? strings.scan.bgEpisodes(enrichEpisodesWritten ?? 0, enrichElapsed)
                  : strings.scan.bgMetadata(enrichDone, enrichTotal, enrichFailed, enrichElapsed)
                : strings.scan.enriching}
            </span>
          )}
          {probeRunning && (
            <span className="inline-flex items-center gap-1">
              <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" aria-hidden="true" />
              {hasLiveProbe
                ? strings.scan.bgProbe(probeDone, probeTotal, probeElapsed)
                : strings.scan.probing}
            </span>
          )}
          {trickplayQueued && (
            <span className="inline-flex items-center gap-1">
              <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" aria-hidden="true" />
              {strings.scan.bgTrickplay(trickplayDone, trickplayTotal, trickplayElapsed)}
            </span>
          )}
        </>
      ) : (
        <>
          {completedEnrichment && <span className="block">{completedEnrichment}</span>}
          {library.last_scan_at != null ? (
            <span>{strings.admin.scan.lastComplete}</span>
          ) : (
            <span>{strings.admin.libraries.neverScanned}</span>
          )}
        </>
      )}
    </div>
  );
}
