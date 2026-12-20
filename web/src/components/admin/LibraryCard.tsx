import { useEffect, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { AlertCircle, Film, Folder, Loader2, MoreVertical, Pencil, Play, Trash2, Tv } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/DropdownMenu";
import { Progress } from "@/components/ui/Progress";
import {
  useStartScan,
  useScanProgress,
} from "@/hooks/use-scan";
import {
  isLibraryBackgroundActive,
  isShowFirstRun,
  type ScanProgressState,
  phasesElapsed,
} from "@/hooks/scan-state";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { LIBRARY_TYPE_LABELS, asLibraryType } from "@/lib/constants";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

/** One library card. Its footer is live-only: walk progress while scanning,
 *  background pool lines while any is active, then the last-scan summary. */
export function LibraryCard({ library, onDelete }: { library: LibraryResponse; onDelete: () => void }) {
  const navigate = useNavigate();
  const startScan = useStartScan();
  const ticker = useScanProgress(library.id);
  const [scanError, setScanError] = useState<string | null>(null);

  // Walk vs background are distinct signals — never OR them; the pool lines
  // are additive.
  const scanning = library.scan_status === "scanning" || ticker?.phase === "walk";
  // Scan-button gating only; `ticker` is undefined on a fresh mount.
  const processing = library.enrichment_status === "running" || library.probe_status === "running";
  const busyForScan = scanning || processing || isLibraryBackgroundActive(ticker, library);
  const LibraryIcon = library.type === "movie" ? Film : library.type === "tv" ? Tv : Folder;

  // Clear any stale start-scan error once the walk begins.
  useEffect(() => {
    if (ticker !== undefined && ticker.phase !== "idle") {
      setScanError(null);
    }
  }, [ticker]);

  return (
    <article className="flex min-h-56 min-w-0 flex-col rounded-2xl border chrome-border bg-linear-to-br from-surface-container-high to-surface-container p-6">
      <div className="flex items-start justify-between gap-3">
        <LibraryIcon className="size-14 shrink-0 rounded-xl bg-accent-sea-glass/10 p-3.5 text-accent-sea-glass" aria-hidden="true" />
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-headline-md font-headline-md text-on-surface">{library.name}</h2>
          <Badge variant="accent" className="mt-1">
            {LIBRARY_TYPE_LABELS[asLibraryType(library.type)]}
          </Badge>
        </div>
        <DropdownMenu
          label={strings.admin.libraries.cardMenu(library.name)}
          trigger={
            <span className="flex size-9 items-center justify-center rounded-lg text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface">
              <MoreVertical className="h-4 w-4" aria-hidden="true" />
            </span>
          }
        >
          <DropdownMenuItem
            onSelect={() => {
              if (busyForScan) return;
              setScanError(null);
              startScan.mutate(library.id, {
                onError: (error) => {
                  setScanError(isApiError(error) ? apiErrorMessage(error) : strings.common.unknownError);
                },
              });
            }}
            disabled={busyForScan}
          >
            <Play className="h-4 w-4" aria-hidden="true" />
            {busyForScan ? strings.admin.scan.scanning : strings.admin.scan.runNow}
          </DropdownMenuItem>
          <DropdownMenuItem
            onSelect={() => {
              void navigate({ to: "/admin/libraries/new", search: { library: library.id } });
            }}
          >
            <Pencil className="h-4 w-4" aria-hidden="true" />
            {strings.admin.libraries.edit}
          </DropdownMenuItem>
          <DropdownMenuItem destructive onSelect={onDelete}>
            <Trash2 className="h-4 w-4" aria-hidden="true" />
            {strings.admin.libraries.delete}
          </DropdownMenuItem>
        </DropdownMenu>
      </div>

      <p className="mt-5 truncate font-mono text-sm text-on-surface-variant" dir="ltr" title={library.path}>{library.path}</p>
      <p className="mt-2 text-body-lg font-medium text-on-surface">{strings.admin.itemsCount(library.item_count)}</p>

      <div className="mt-auto pt-4">
        <ScanStatusSection library={library} ticker={ticker} scanning={scanning} scanError={scanError} />
      </div>
    </article>
  );
}

/** Footer: live walk/pool lines, otherwise the last-scan summary. */
function ScanStatusSection({
  library,
  ticker,
  scanning,
  scanError,
}: {
  library: LibraryResponse;
  ticker: ScanProgressState | undefined;
  scanning: boolean;
  scanError: string | null;
}) {
  const walkPercent = scanning ? 0 : 100;

  // The ticker refines while running; the API is the authority once complete.
  const enrichDone = ticker?.enrichDone ?? library.enrichment_done;
  const enrichTotal = ticker?.enrichTotal ?? library.enrichment_total;
  const enrichFailed = ticker?.enrichFailed ?? library.enrichment_failed;
  const probeDone = ticker?.probeDone ?? library.probe_done;
  const probeTotal = ticker?.probeTotal ?? library.probe_total;

  // While a run is in flight the API counters are the enqueue snapshot (0), so
  // render live numbers only once the ticker reports them. A show-first (TV)
  // run reports episodes written instead of item counters.
  const enrichEpisodesWritten = ticker?.enrichEpisodesWritten;
  const showFirstRun = isShowFirstRun(ticker ?? {});
  const hasLiveEnrichment = ticker?.enrichTotal !== undefined || showFirstRun;
  const hasLiveProbe = ticker?.probeTotal !== undefined;

  // Live per-phase elapsed time, so the long tail is attributed to the right pool.
  const { enrichElapsed, probeElapsed } = phasesElapsed(ticker ?? {});

  const enrichmentLine =
    library.enrichment_status === "running" ? (
      <p className="flex items-center gap-1.5">
        <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" aria-hidden="true" />
        {hasLiveEnrichment
          ? showFirstRun
            ? strings.scan.bgEpisodes(enrichEpisodesWritten ?? 0, enrichElapsed, ticker?.enrichShowsFailed)
            : strings.scan.bgMetadata(enrichDone, enrichTotal, enrichFailed, enrichElapsed)
          : strings.scan.enriching}
      </p>
    ) : null;

  const probeLine =
    library.probe_status === "running" ? (
      <p className="flex items-center gap-1.5">
        <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" aria-hidden="true" />
        {hasLiveProbe ? strings.scan.bgProbe(probeDone, probeTotal, probeElapsed) : strings.scan.probing}
      </p>
    ) : null;

  // Once no pool is active the footer shows only the last-scan summary; the
  // stats lines are live-only.
  const hasActivePool =
    library.enrichment_status === "running" || library.probe_status === "running";

  return (
    <>
      {scanning ? (
        <div className="space-y-1.5">
          <Progress value={walkPercent} indeterminate className="h-1.5" />
          <p className="flex items-center gap-1.5 text-xs text-accent-sea-glass">
            {strings.admin.libraries.scanning}
          </p>
        </div>
      ) : hasActivePool ? (
        <div className="space-y-1 text-xs text-on-surface-variant">
          {enrichmentLine}
          {probeLine}
        </div>
      ) : (
        <p className="text-xs text-on-surface-variant">
          {library.last_scan_at != null
            ? strings.admin.libraries.lastScan(formatRelativeTime(library.last_scan_at))
            : strings.admin.libraries.neverScanned}
        </p>
      )}

      {scanError && (
        <p role="alert" className="mt-2 flex items-center gap-1.5 text-xs text-error">
          <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          {scanError}
        </p>
      )}
    </>
  );
}
