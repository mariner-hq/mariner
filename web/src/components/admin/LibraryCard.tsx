import { useEffect, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { AlertCircle, Loader2, MoreVertical, Pencil, Play, Trash2 } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/DropdownMenu";
import { Progress } from "@/components/ui/Progress";
import {
  useStartScan,
  useScanProgress,
} from "@/hooks/use-scan";
import {
  isBackgroundProcessing,
  isShowFirstRun,
  type ScanProgressState,
  phasesElapsed,
} from "@/hooks/scan-state";
import { isApiError } from "@/lib/api";
import { LIBRARY_TYPE_LABELS, asLibraryType } from "@/lib/constants";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

/** One library card: name, type badge, path, item count, and a status footer
 *  ([`ScanStatusSection`]). After the walk, the background pool lines
 *  (enrichment/probe/trickplay) render additively from their own statuses: the
 *  phase and terminal counters come from the API (server authority), and the
 *  SSE ticker only refines the counter numbers while the API says `running`. */
export function LibraryCard({ library, onDelete }: { library: LibraryResponse; onDelete: () => void }) {
  const navigate = useNavigate();
  const startScan = useStartScan();
  const ticker = useScanProgress(library.id);
  const [scanError, setScanError] = useState<string | null>(null);

  // Walk vs background are distinct signals — never OR them together. The
  // walk is the only exclusive branch; the pool lines are additive.
  const scanning = library.scan_status === "scanning" || ticker?.phase === "walk";
  // Scan button gating only: walk + API background phase + ticker-reported
  // background work (trickplay). NB: `ticker` is undefined on a fresh mount —
  // never dereference it bare.
  const processing = library.enrichment_status === "running" || library.probe_status === "running";
  const busyForScan = scanning || processing || isBackgroundProcessing(ticker ?? {});

  // Clear any stale start-scan error once the walk begins.
  useEffect(() => {
    if (ticker !== undefined && ticker.phase !== "idle") {
      setScanError(null);
    }
  }, [ticker]);

  return (
    <article className="flex flex-1 flex-col rounded-xl border border-outline-variant/30 bg-surface-container-high p-5">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0">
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
                  setScanError(isApiError(error) ? error.message : strings.common.unknownError);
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

      <p className="mt-3 truncate font-mono text-xs text-on-surface-variant">{library.path}</p>
      <p className="mt-1 text-sm text-on-surface-variant">{strings.admin.itemsCount(library.item_count)}</p>

      <div className="mt-auto pt-4">
        <ScanStatusSection library={library} ticker={ticker} scanning={scanning} scanError={scanError} />
      </div>
    </article>
  );
}

/** The card's status footer: walk progress while scanning, additive background
 *  pool lines (enrichment/probe/trickplay) while any is active, otherwise the
 *  relative-time summary — plus the start-scan error line. */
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

  // Counters: the ticker refines while running; the API is the fallback and
  // the authority once the run completes.
  const enrichDone = ticker?.enrichDone ?? library.enrichment_done;
  const enrichTotal = ticker?.enrichTotal ?? library.enrichment_total;
  const enrichFailed = ticker?.enrichFailed ?? library.enrichment_failed;
  const probeDone = ticker?.probeDone ?? library.probe_done;
  const probeTotal = ticker?.probeTotal ?? library.probe_total;
  const trickplayQueued = ticker?.trickplayQueued ?? 0;
  const trickplayDone = ticker?.trickplayDone ?? 0;
  const trickplayTotal = Math.max(ticker?.trickplayTotal ?? 0, trickplayQueued);
  const trickplayActive = trickplayTotal > 0 && trickplayDone < trickplayTotal;

  // The API's persisted counters are the enqueue snapshot (done=0) while a
  // run is in flight — rendering them before the first SSE progress tick
  // would show a misleading "0 processed". Only render live numbers once the
  // ticker has actually reported them. A show-first (TV) run reports the
  // episodes-written count instead of item counters (D7).
  const enrichEpisodesWritten = ticker?.enrichEpisodesWritten;
  const showFirstRun = isShowFirstRun(ticker ?? {});
  const hasLiveEnrichment = ticker?.enrichTotal !== undefined || showFirstRun;
  const hasLiveProbe = ticker?.probeTotal !== undefined;

  // Live elapsed per phase — honest timings, so the long tail (trickplay
  // churn on a slow machine) is attributed to the right pool instead of
  // looking like a slow probe/walk. Only rendered once a phase has begun.
  const { enrichElapsed, probeElapsed, trickplayElapsed } = phasesElapsed(ticker ?? {});

  const enrichmentLine =
    library.enrichment_status === "running" ? (
      <p className="flex items-center gap-1.5">
        <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" />
        {hasLiveEnrichment
          ? showFirstRun
            ? strings.scan.bgEpisodes(enrichEpisodesWritten ?? 0, enrichElapsed)
            : strings.scan.bgMetadata(enrichDone, enrichTotal, enrichFailed, enrichElapsed)
          : strings.scan.enriching}
      </p>
    ) : null;

  const probeLine =
    library.probe_status === "running" ? (
      <p className="flex items-center gap-1.5">
        <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" />
        {hasLiveProbe ? strings.scan.bgProbe(probeDone, probeTotal, probeElapsed) : strings.scan.probing}
      </p>
    ) : null;

  // Trickplay has no persisted status — the ticker is its only source; it
  // disappears once generation finishes so it can't leave a stuck ✓ label.
  const trickplayLine = trickplayActive ? (
    <p className="flex items-center gap-1.5">
      <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" />
      {strings.scan.bgTrickplay(trickplayDone, trickplayTotal, trickplayElapsed)}
    </p>
  ) : null;

  // A pool is "active" when it's still processing. Once none are active, the
  // footer shows the relative-time summary (never a stuck ✓ Complete label).
  const hasActivePool =
    library.enrichment_status === "running" || library.probe_status === "running" || trickplayActive;

  // Completed-run summary: the persisted final counters, shown once the run is
  // done — a movie library reports "N processed · M failed", a show-first (TV)
  // library reports its episodes-written count (D7). Hidden when the run had
  // nothing to report.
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
          {trickplayLine}
        </div>
      ) : (
        <div className="space-y-1 text-xs text-on-surface-variant">
          {completedEnrichment && <p>{completedEnrichment}</p>}
          <p>
            {library.last_scan_at != null
              ? strings.admin.libraries.lastScan(formatRelativeTime(library.last_scan_at))
              : strings.admin.libraries.neverScanned}
          </p>
        </div>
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
