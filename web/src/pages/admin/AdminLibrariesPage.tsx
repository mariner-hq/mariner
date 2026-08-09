import { useEffect, useState } from "react";
import { Link, useNavigate } from "@tanstack/react-router";
import { AlertCircle, Check, HardDrive, HelpCircle, Loader2, MoreVertical, Pencil, Play, Plus, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { Progress } from "@/components/ui/progress";
import { Tooltip } from "@/components/ui/tooltip";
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

/** One library card: name, type badge, path, item count, status line — and
 *  live scan progress while a walk runs. After scan completes, background
 *  pool progress (enrichment, probe, trickplay) is shown as passive status. */
function LibraryCard({ library, onDelete }: { library: LibraryResponse; onDelete: () => void }) {
  const navigate = useNavigate();
  const startScan = useStartScan();
  const scanState = useScanProgress(library.id);
  const [scanError, setScanError] = useState<string | null>(null);
  // Scanning: persisted status is "scanning" OR SSE shows the walk phase.
  const scanning = library.scan_status === "scanning" || scanState?.phase === "walk";
  const walkPercent = scanning ? 0 : 100;
  // Show pool status lines while background pools are actively processing.
  // After they finish, fall through to "last scan" even though phase is
  // still "complete" in React state (localStorage was cleaned up on completion).
  const processing = scanState !== undefined && isBackgroundProcessing(scanState);

  // Clear any stale start-scan error once the walk begins.
  useEffect(() => {
    if (scanState !== undefined && scanState.phase !== "idle") {
      setScanError(null);
    }
  }, [scanState]);

  const enrichDone = scanState?.enrichDone ?? 0;
  const enrichTotal = scanState?.enrichTotal ?? 0;
  const enrichFailed = scanState?.enrichFailed ?? 0;
  const probeDone = scanState?.probeDone ?? 0;
  const probeTotal = scanState?.probeTotal ?? 0;
  const trickplayQueued = scanState?.trickplayQueued ?? 0;
  const trickplayDone = scanState?.trickplayDone ?? 0;
  const trickplayTotal = Math.max(scanState?.trickplayTotal ?? 0, trickplayQueued);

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
              if (scanning || processing) return;
              setScanError(null);
              startScan.mutate(library.id, {
                onError: (error) => {
                  setScanError(isApiError(error) ? error.message : strings.common.unknownError);
                },
              });
            }}
            disabled={scanning || processing}
          >
            <Play className="h-4 w-4" aria-hidden="true" />
            {scanning || processing ? strings.admin.scan.scanning : strings.admin.scan.runNow}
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
        ) : processing ? (
          // Pools actively processing — show live counters.
          <div className="space-y-1 text-xs text-on-surface-variant">
            {enrichTotal > 0 && (
              <p className="flex items-center gap-1.5">
                {enrichDone >= enrichTotal ? <Check className="h-3 w-3 text-accent-sea-glass" /> : <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" />}
                {strings.scan.bgMetadata(enrichDone, enrichTotal, enrichFailed)}
                {enrichTotal < library.item_count && (
                  <Tooltip
                    content={strings.scan.bgMetadataPartial}
                    side="top"
                  >
                    <HelpCircle className="h-3 w-3 shrink-0 cursor-help text-on-surface-variant" />
                  </Tooltip>
                )}
              </p>
            )}
            {probeTotal > 0 && (
              <p className="flex items-center gap-1.5">
                {probeDone >= probeTotal ? <Check className="h-3 w-3 text-accent-sea-glass" /> : <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" />}
                {strings.scan.bgProbe(probeDone, probeTotal)}
              </p>
            )}
            {trickplayTotal > 0 && (
              <p className="flex items-center gap-1.5">
                {trickplayDone >= trickplayTotal ? <Check className="h-3 w-3 text-accent-sea-glass" /> : <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" />}
                {strings.scan.bgTrickplay(trickplayDone, trickplayTotal)}
              </p>
            )}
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
