import { useState } from "react";
import { Archive, Download, RotateCcw, Trash2, X } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Banner } from "@/components/ui/Banner";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { useBackups, useCreateBackup, useDeleteBackup, useRestoreBackup } from "@/hooks/use-backups";
import { isApiError } from "@/lib/api";
import { formatBytes, formatDate } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type BackupResponse = components["schemas"]["BackupResponse"];
type RestoreAcceptedResponse = components["schemas"]["RestoreAcceptedResponse"];

/** Backup & restore — create, download, delete, and restore snapshots. */
export function AdminBackupPage() {
  const { data: backups = [], isPending, isError, refetch } = useBackups();
  const createBackup = useCreateBackup();
  const deleteBackup = useDeleteBackup();
  const restoreBackup = useRestoreBackup();
  const [deleteTarget, setDeleteTarget] = useState<BackupResponse | null>(null);
  const [restoreTarget, setRestoreTarget] = useState<BackupResponse | null>(null);
  const [restoreAccepted, setRestoreAccepted] = useState<RestoreAcceptedResponse | null>(null);
  const [mutationError, setMutationError] = useState<string | null>(null);

  function confirmRestore() {
    if (!restoreTarget) return;
    setMutationError(null);
    restoreBackup.mutate(restoreTarget.id, {
      onSuccess: (accepted) => {
        setRestoreTarget(null);
        setRestoreAccepted(accepted);
      },
      onError: (err) => setMutationError(isApiError(err) ? err.message : strings.common.unknownError),
    });
  }

  function confirmDelete() {
    if (!deleteTarget) return;
    setMutationError(null);
    deleteBackup.mutate(deleteTarget.id, {
      onSuccess: () => setDeleteTarget(null),
      onError: (err) => setMutationError(isApiError(err) ? err.message : strings.common.unknownError),
    });
  }

  const backupMutating = deleteBackup.isPending || restoreBackup.isPending;

  return (
    <AdminPageLayout
      title={strings.admin.backups.title}
      body={strings.admin.overview.backupsBody}
      actions={
        <Button
          variant="accent"
          className="gap-2"
          onClick={() =>
            createBackup.mutate(undefined, {
              onError: (err) => setMutationError(isApiError(err) ? err.message : strings.common.unknownError),
            })
          }
          disabled={createBackup.isPending}
        >
          <Archive className="h-4 w-4" aria-hidden="true" />
          {createBackup.isPending ? strings.admin.backupsReal.creating : strings.admin.backupsReal.create}
        </Button>
      }
    >
      {restoreAccepted !== null && restoreAccepted.restart_required && (
        <Banner variant="info" className="justify-between">
          <span>{restoreAccepted.message || strings.admin.backupsReal.restoreAccepted}</span>
          <button
            type="button"
            onClick={() => setRestoreAccepted(null)}
            className="rounded-sm p-1 text-on-secondary-container transition-colors hover:bg-secondary-container/70"
            aria-label={strings.common.closeDialog}
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </Banner>
      )}
      {mutationError && (
        <p role="alert" className="text-sm text-error">
          {mutationError}
        </p>
      )}

      {isPending ? (
        <PageSkeleton shape="table" />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : backups.length === 0 ? (
        <EmptyState title={strings.admin.backupsReal.empty} body={strings.admin.backupsReal.emptyBody} />
      ) : (
        <Table className="mt-4">
          <TableHeader>
            <TableRow>
              <TableHead>{strings.admin.backupsReal.name}</TableHead>
              <TableHead>{strings.admin.backupsReal.createdBy}</TableHead>
              <TableHead>{strings.admin.backupsReal.date}</TableHead>
              <TableHead>{strings.admin.backupsReal.size}</TableHead>
              <TableHead>
                <span className="sr-only">{strings.admin.backupsReal.restore}</span>
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {backups.map((backup) => (
              <TableRow key={backup.id}>
                <TableCell className="max-w-72">
                  <span className="block truncate font-mono text-xs text-on-surface">{backup.file_name}</span>
                </TableCell>
                <TableCell>{backup.created_by ?? "—"}</TableCell>
                <TableCell className="text-on-surface-variant">{formatDate(backup.created_at)}</TableCell>
                <TableCell className="text-on-surface-variant">{formatBytes(backup.size_bytes)}</TableCell>
                <TableCell className="text-right">
                  <div className="flex items-center justify-end gap-2">
                    <Button variant="outline" size="sm" asChild>
                      <a href={`/api/v1/backups/${backup.id}`}>
                        <Download className="h-4 w-4" aria-hidden="true" />
                        {strings.admin.backupsReal.download}
                      </a>
                    </Button>
                    <Button variant="outline" size="sm" className="gap-1" onClick={() => setRestoreTarget(backup)} disabled={backupMutating}>
                      <RotateCcw className="h-4 w-4" aria-hidden="true" />
                      {strings.admin.backupsReal.restore}
                    </Button>
                    <Button variant="outline" size="sm" className="gap-1" onClick={() => setDeleteTarget(backup)} disabled={backupMutating}>
                      <Trash2 className="h-4 w-4" aria-hidden="true" />
                      {strings.admin.backupsReal.delete}
                    </Button>
                  </div>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}

      <Dialog
        open={restoreTarget !== null}
        onOpenChange={(open) => {
          if (!open) setRestoreTarget(null);
        }}
        title={strings.admin.backupsReal.restoreTitle}
        description={strings.admin.backupsReal.restoreBody}
      >
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => setRestoreTarget(null)}>
            {strings.common.cancel}
          </Button>
          <Button variant="destructive" onClick={confirmRestore} disabled={restoreBackup.isPending}>
            {strings.admin.backupsReal.restore}
          </Button>
        </div>
      </Dialog>

      <Dialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={strings.admin.backupsReal.deleteTitle(deleteTarget?.file_name ?? "")}
      >
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => setDeleteTarget(null)}>
            {strings.common.cancel}
          </Button>
          <Button variant="destructive" onClick={confirmDelete} disabled={deleteBackup.isPending}>
            {deleteBackup.isPending ? strings.admin.libraries.deleting : strings.admin.backupsReal.delete}
          </Button>
        </div>
      </Dialog>
    </AdminPageLayout>
  );
}
