import { useEffect, useState } from "react";
import { Link, useNavigate } from "@tanstack/react-router";
import { AlertCircle, HardDrive, Loader2, MoreVertical, Pencil, Play, Plus, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { LoadingState } from "@/components/ui/loading-state";
import { Progress } from "@/components/ui/progress";

import { useDeleteLibrary, useLibraries } from "@/hooks/use-libraries";
import { isBackgroundProcessing, useScanProgress, useStartScan } from "@/hooks/use-scan";
import { isApiError } from "@/lib/api";
import { LIBRARY_TYPE_LABELS, asLibraryType } from "@/lib/constants";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

/** Admin library list — source cards with live scan state (P11.1/P11.3, MAR-101). */
export function AdminLibrariesPage() {
  const { data: libraries = [], isPending } = useLibraries({
    // Poll while any library has an active walk or background run — the API
    // is authoritative (Step 9); SSE only refines the live counters.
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
  const [deleteTarget, setDeleteTarget] = useState<LibraryResponse | null>(null);
  const deleteLibrary = useDeleteLibrary();
  const [deleting, setDeleting] = useState(false);

  async function confirmDelete() {
    if (!deleteTarget) return;
    setDeleting(true);
    try {
      await deleteLibrary.mutateAsync(deleteTarget.id);
      setDeleteTarget(null);
    } finally {
      setDeleting(false);
    }
  }

  return (
    <AdminPageLayout
      title={strings.admin.nav.libraries}
      body={strings.admin.overview.librariesBody}
      actions={
        <Link to="/admin/libraries/new" search={{ library: undefined }}>
          <Button variant="accent" className="gap-2">
            <Plus className="h-4 w-4" aria-hidden="true" />
            {strings.admin.libraries.add}
          </Button>
        </Link>
      }
    >
      {isPending ? (
        <LoadingState label={strings.common.loading} />
      ) : libraries.length === 0 ? (
        <div className="rounded-xl border border-dashed border-outline-variant px-6 py-12 text-center">
          <HardDrive className="mx-auto h-8 w-8 text-on-surface-variant" aria-hidden="true" />
          <h2 className="mt-3 text-headline-md font-headline-md text-on-surface">{strings.admin.libraries.emptyTitle}</h2>
          <p className="mt-1 text-body-md text-on-surface-variant">{strings.admin.libraries.emptyBody}</p>
        </div>
      ) : (
        <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-3">
          {libraries.map((library) => (
            <LibraryCard key={library.id} library={library} onDelete={() => setDeleteTarget(library)} />
          ))}
          <Link
            to="/admin/libraries/new"
            search={{ library: undefined }}
            className="flex min-h-36 items-center justify-center gap-2 rounded-xl border border-dashed border-outline-variant text-on-surface-variant transition-colors hover:border-accent-sea-glass hover:text-accent-sea-glass"
          >
            <Plus className="h-5 w-5" aria-hidden="true" />
            {strings.admin.libraries.add}
          </Link>
        </div>
      )}

      <Dialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={strings.admin.libraries.deleteTitle}
        description={strings.admin.libraries.deleteBody}
      >
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => setDeleteTarget(null)}>
            {strings.admin.libraries.cancel}
          </Button>
          <Button variant="destructive" onClick={() => void confirmDelete()} disabled={deleting}>
            {deleting ? strings.admin.libraries.deleting : strings.admin.users.delete}
          </Button>
        </div>
      </Dialog>
    </AdminPageLayout>
  );
}

/** One library card: name, type badge, path, item count, status line — and
 *  live scan progress while a walk runs. After the walk, the background pool
 *  lines (enrichment/probe/trickplay) render additively from their own
 *  statuses: the phase and terminal counters come from the API (server
 *  authority), and the SSE ticker only refines the counter numbers while the
 *  API says `running`. */
function LibraryCard({ library, onDelete }: { library: LibraryResponse; onDelete: () => void }) {
  const navigate = useNavigate();
  const startScan = useStartScan();
  const ticker = useScanProgress(library.id);
  const [scanError, setScanError] = useState<string | null>(null);

  // Walk vs background are distinct signals — never OR them together. The
  // walk is the only exclusive branch; the pool lines are additive.
  const scanning = library.scan_status === "scanning" || ticker?.phase === "walk";
  const walkPercent = scanning ? 0 : 100;
  // API-driven background phase. Trickplay is deliberately NOT here — its line
  // is ticker-driven (Step 10 defers persisted trickplay status); the Scan
  // button still follows it via `isBackgroundProcessing(ticker ?? {})`.
  const processing =
    library.enrichment_status === "running" || library.probe_status === "running";
  // Scan button gating only: walk + API background phase + ticker-reported
  // background work (trickplay). NB: `ticker` is undefined on a fresh mount —
  // never dereference it bare.
  const busyForScan = scanning || processing || isBackgroundProcessing(ticker ?? {});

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
  // ticker has actually reported them.
  const hasLiveEnrichment = ticker?.enrichTotal !== undefined;
  const hasLiveProbe = ticker?.probeTotal !== undefined;

  // Clear any stale start-scan error once the walk begins.
  useEffect(() => {
    if (ticker !== undefined && ticker.phase !== "idle") {
      setScanError(null);
    }
  }, [ticker]);

  // Enrichment line — only while the pool is running. Live counters when the
  // ticker has reported them; otherwise a generic spinner label.
  const enrichmentLine =
    library.enrichment_status === "running" ? (
      <p className="flex items-center gap-1.5">
        <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" />
        {hasLiveEnrichment
          ? strings.scan.bgMetadata(enrichDone, enrichTotal, enrichFailed)
          : strings.scan.enriching}
      </p>
    ) : null;

  // Probe line — only while the pool is running (same generic/live split).
  const probeLine =
    library.probe_status === "running" ? (
      <p className="flex items-center gap-1.5">
        <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" />
        {hasLiveProbe
          ? strings.scan.bgProbe(probeDone, probeTotal)
          : strings.scan.probing}
      </p>
    ) : null;

  // Trickplay line: ticker-driven and shown only while active (no persisted
  // status yet — Step 10); it disappears once generation finishes so it can't
  // leave a stuck ✓ Complete label.
  const trickplayLine =
    trickplayActive ? (
      <p className="flex items-center gap-1.5">
        <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" />
        {strings.scan.bgTrickplay(trickplayDone, trickplayTotal)}
      </p>
    ) : null;

  // A pool is "active" when it's still processing. Once none are active, the
  // card shows the relative-time summary (not a stuck ✓ Complete label).
  const hasActivePool =
    library.enrichment_status === "running" ||
    library.probe_status === "running" ||
    trickplayActive;

  return (
    <article className="flex flex-col rounded-xl border border-outline-variant/30 bg-surface-container p-5">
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
            <span className="flex size-9 items-center justify-center rounded-lg text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-on-surface">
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
            {strings.admin.users.delete}
          </DropdownMenuItem>
        </DropdownMenu>
      </div>

      <p className="mt-3 truncate font-mono text-xs text-on-surface-variant">{library.path}</p>
      <p className="mt-1 text-sm text-on-surface-variant">{strings.admin.itemsCount(library.item_count)}</p>

      <div className="mt-auto pt-4">
        {scanning ? (
          <div className="space-y-1.5">
            <Progress value={walkPercent} indeterminate className="h-1.5" />
            <p className="flex items-center gap-1.5 text-xs text-accent-sea-glass">
              {strings.admin.libraries.scanning}
            </p>
          </div>
        ) : hasActivePool ? (
          // Background pools — additive lines while any pool is active. Once
          // none are active, the card falls through to the relative-time
          // summary (never both at once, and never a stuck ✓ Complete label).
          <div className="space-y-1 text-xs text-on-surface-variant">
            {enrichmentLine}
            {probeLine}
            {trickplayLine}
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
      </div>
    </article>
  );
}
