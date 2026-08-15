import { useState } from "react";
import { Link, useNavigate } from "@tanstack/react-router";
import { CalendarClock, HardDrive, Plus } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { LibraryCard } from "@/components/admin/LibraryCard";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";

import { useDeleteLibrary, useLibraries } from "@/hooks/use-libraries";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

/** Admin library list — source cards with live scan state (P11.1/P11.3, MAR-101). */
export function AdminLibrariesPage() {
  const navigate = useNavigate();
  const { data: libraries = [], isPending, isError, refetch } = useLibraries({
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
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const deleteLibrary = useDeleteLibrary();
  const [deleting, setDeleting] = useState(false);

  async function confirmDelete() {
    if (!deleteTarget) return;
    setDeleting(true);
    setDeleteError(null);
    try {
      await deleteLibrary.mutateAsync(deleteTarget.id);
      setDeleteTarget(null);
    } catch (err) {
      setDeleteError(isApiError(err) ? err.message : strings.common.unknownError);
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
          <h2 className="mt-3 text-headline-md font-headline-md text-on-surface">{strings.admin.libraries.emptyTitle}</h2>
          <p className="mt-1 text-body-md text-on-surface-variant">{strings.admin.libraries.emptyBody}</p>
        </div>
      ) : (
        <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-3">
          {libraries.map((library) => (
            <div key={library.id} className="space-y-2">
              <LibraryCard library={library} onDelete={() => setDeleteTarget(library)} />
              <Button
                variant="outline"
                size="sm"
                className="w-full gap-1.5"
                onClick={() => void navigate({ to: "/admin/scan", search: { library: library.id, schedule: true } })}
              >
                <CalendarClock className="h-4 w-4" aria-hidden="true" />
                {strings.admin.schedules.add}
              </Button>
            </div>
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
            {deleting ? strings.admin.libraries.deleting : strings.admin.libraries.delete}
          </Button>
        </div>
        {deleteError && (
          <p role="alert" className="text-body-sm text-error">
            {deleteError}
          </p>
        )}
      </Dialog>
    </AdminPageLayout>
  );
}
