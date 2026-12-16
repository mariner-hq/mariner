import { useState } from "react";
import { Link } from "@tanstack/react-router";
import { CalendarClock, Plus } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { LibraryCard } from "@/components/admin/LibraryCard";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";

import { useDeleteLibrary, useLibraries } from "@/hooks/use-libraries";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

export function AdminLibrariesPage() {
  const { data: libraries = [], isPending, isError, refetch } = useLibraries({
    // Poll while any library has an active walk or background run — the API is authoritative,
    // SSE only refines the live counters.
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
      setDeleteError(isApiError(err) ? apiErrorMessage(err) : strings.common.unknownError);
    } finally {
      setDeleting(false);
    }
  }

  return (
    <AdminPageLayout
      title={strings.admin.nav.libraries}
      body={strings.admin.overview.librariesBody}
      actions={
        <div className="flex flex-wrap gap-3">
          <Button asChild variant="outline">
            <Link to="/admin/tasks">
              <CalendarClock className="size-4" aria-hidden="true" />
              {strings.admin.schedules.add}
            </Link>
          </Button>
          <Button asChild variant="accent">
            <Link to="/admin/libraries/new" search={{ library: undefined }}>
              <Plus className="size-5" aria-hidden="true" />
              {strings.admin.libraries.add}
            </Link>
          </Button>
        </div>
      }
    >
      {isPending ? (
        <PageSkeleton shape="cards" />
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
        <EmptyState title={strings.admin.libraries.emptyTitle} body={strings.admin.libraries.emptyBody} />
      ) : (
        <div className="grid gap-5 sm:grid-cols-2 2xl:grid-cols-3">
          {libraries.map((library) => (
            <LibraryCard key={library.id} library={library} onDelete={() => setDeleteTarget(library)} />
          ))}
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
