import { useEffect, useState } from "react";
import { Link, useNavigate } from "@tanstack/react-router";
import { AlertCircle, HardDrive, MoreVertical, Pencil, Play, Plus, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { Progress } from "@/components/ui/progress";
import { useDeleteLibrary, useLibraries } from "@/hooks/use-libraries";
import { isScanMeasurementComplete, useScanProgress, useStartScan } from "@/hooks/use-scan";
import { isApiError } from "@/lib/api";
import { LIBRARY_TYPE_LABELS, asLibraryType } from "@/lib/constants";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

/** Admin library list — source cards with live scan state (11 libraries list,
 *  P11.1/P11.3, MAR-101). */
export function AdminLibrariesPage() {
  const { data: libraries = [] } = useLibraries();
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
      {libraries.length === 0 ? (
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

/** One library card: name, type badge, path, item count, status line — and a
 *  live progress bar while a scan runs (each card owns its scan subscription). */
function LibraryCard({ library, onDelete }: { library: LibraryResponse; onDelete: () => void }) {
  const navigate = useNavigate();
  const startScan = useStartScan();
  const scanState = useScanProgress(library.id);
  const [scanError, setScanError] = useState<string | null>(null);
  const scanning = library.scan_status === "scanning" || (scanState !== undefined && scanState.phase !== "complete");
  // Probe/enrichment may drain to 100% while the pipeline still runs (trickplay
  // publishes no progress events) — don't show a dead "100%" until completion.
  const measurementComplete = scanState !== undefined && isScanMeasurementComplete(scanState);

  // Clear any stale start-scan error once the pipeline begins producing events.
  useEffect(() => {
    if (scanState !== undefined && scanState.phase !== "idle") {
      setScanError(null);
    }
  }, [scanState]);
  const percent =
    scanState?.phase === "probe" && (scanState.probeTotal ?? 0) > 0
      ? Math.round(((scanState.probeDone ?? 0) / (scanState.probeTotal ?? 0)) * 100)
      : scanState?.phase === "enrich" && (scanState.enrichTotal ?? 0) > 0
        ? Math.round(((scanState.enrichDone ?? 0) / (scanState.enrichTotal ?? 0)) * 100)
        : scanState?.phase === "complete"
          ? 100
          : 0;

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
            <span className="rounded-md p-1.5 text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-on-surface">
              <MoreVertical className="h-4 w-4" aria-hidden="true" />
            </span>
          }
        >
          <DropdownMenuItem onSelect={() => {
              setScanError(null);
              startScan.mutate(library.id, {
                onError: (error) => {
                  setScanError(isApiError(error) ? error.message : strings.common.unknownError);
                },
              });
            }}>
            <Play className="h-4 w-4" aria-hidden="true" />
            {strings.admin.scan.runNow}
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
            <Progress value={percent} indeterminate={percent === 0 || measurementComplete} className="h-1.5" />
            <p className="flex items-center gap-1.5 text-xs text-accent-sea-glass">
              {strings.admin.libraries.scanning}
              {!measurementComplete && percent > 0 && `${percent}%`}
            </p>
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
