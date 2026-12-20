import { useState } from "react";
import { AlertCircle, Image, Loader2, Play } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { TableCell, TableRow } from "@/components/ui/Table";
import { useStartScan, useScanProgress } from "@/hooks/use-scan";
import {
  isLibraryBackgroundActive,
  isShowFirstRun,
  phasesElapsed,
  type ScanProgressState,
} from "@/hooks/scan-state";
import { useGenerateTrickplay } from "@/hooks/use-trickplay-generate";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

/** One library's scan row: live per-phase status, the manual thumbnail action,
 *  and Run Now. Schedule editing lives on the Scheduled-tasks page. */
export function ScanRow({ library }: { library: LibraryResponse }) {
  const startScan = useStartScan();
  const generateTrickplay = useGenerateTrickplay(library.id);
  const ticker = useScanProgress(library.id);
  const [error, setError] = useState<string | null>(null);
  const [report, setReport] = useState<components["schemas"]["TrickplayGenerateResponse"] | null>(null);

  const scanning = library.scan_status === "scanning" || ticker?.phase === "walk";
  const processing =
    library.enrichment_status === "running" || library.probe_status === "running";
  // Same rule as the card: walk + API background phase + ticker-reported work.
  // The server 409 is the backstop for the sub-second cold-mount window
  // (`ticker` is undefined on a fresh mount).
  const disabled = scanning || processing || isLibraryBackgroundActive(ticker, library);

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
        />
      </TableCell>
      <TableCell className="text-end">
        <div className="flex items-center justify-end gap-2">
          {error && (
            <span role="alert" className="me-auto flex items-center gap-1.5 text-xs text-error">
              <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              {error}
            </span>
          )}
          {report && (
            <span className="me-auto text-xs text-on-surface-variant">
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
                    setError(isApiError(err) ? apiErrorMessage(err) : strings.common.unknownError),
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
          <Button
            variant="outline"
            size="sm"
            disabled={disabled}
            className="gap-1.5"
            onClick={() => {
              setError(null);
              startScan.mutate(library.id, {
                onError: (err) => setError(isApiError(err) ? apiErrorMessage(err) : strings.common.unknownError),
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

/** Live per-phase progress lines, not an opaque spinner; counters come from the
 *  SSE ticker refined by the API status. */
function ScanStatusCell({
  library,
  ticker,
  scanning,
}: {
  library: LibraryResponse;
  ticker: ScanProgressState | undefined;
  scanning: boolean;
}) {
  const enrichDone = ticker?.enrichDone ?? library.enrichment_done;
  const enrichTotal = ticker?.enrichTotal ?? library.enrichment_total;
  const enrichFailed = ticker?.enrichFailed ?? library.enrichment_failed;
  const probeDone = ticker?.probeDone ?? library.probe_done;
  const probeTotal = ticker?.probeTotal ?? library.probe_total;
  const { enrichElapsed, probeElapsed } = phasesElapsed(ticker ?? {});

  // Don't show misleading "0 processed" before the first SSE tick. A
  // show-first (TV) run reports episodes-written instead of item counters.
  const enrichEpisodesWritten = ticker?.enrichEpisodesWritten;
  const showFirstRun = isShowFirstRun(ticker ?? {});
  const hasLiveEnrichment = ticker?.enrichTotal !== undefined || showFirstRun;
  const hasLiveProbe = ticker?.probeTotal !== undefined;

  const enrichRunning = library.enrichment_status === "running";
  const probeRunning = library.probe_status === "running";
  const hasActivePool = enrichRunning || probeRunning;

  // Completed-run summary: movies report item counts, show-first runs episodes.
  const completedEnrichment =
    library.enrichment_status === "done" &&
    (library.enrichment_done > 0 ||
      library.enrichment_failed > 0 ||
      library.enrichment_episodes_written > 0)
      ? library.enrichment_episodes_written > 0 && library.enrichment_done === 0
        ? strings.scan.bgEpisodesComplete(library.enrichment_episodes_written)
        : strings.scan.bgMetadataComplete(library.enrichment_done, library.enrichment_total, library.enrichment_failed)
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
