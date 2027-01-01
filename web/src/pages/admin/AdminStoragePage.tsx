import { PAGE_SIZE } from "@/lib/list-page";
import { PageLinks } from "@/components/navigation/PageLinks";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Banner } from "@/components/ui/Banner";
import { Badge } from "@/components/ui/Badge";
import { DOWNLOAD_STATUS_TONE } from "@/components/downloads/status";
import { Button } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Progress } from "@/components/ui/Progress";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { Tooltip } from "@/components/ui/Tooltip";
import { Info } from "lucide-react";
import { useState } from "react";
import { useAdminDownloads, useDeleteAdminDownload } from "@/hooks/use-admin-downloads";
import { useSystemStorage } from "@/hooks/use-system-storage";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { formatBytes, formatRelativeTime } from "@/lib/format";
import { localizedLabel, strings } from "@/lib/strings";
import type { components } from "@/types/api";

type AdminDownloadResponse = components["schemas"]["AdminDownloadResponse"];

/** Storage dashboard: per-library bytes, cache usage, disk gauge, and the admin download list. */
export function AdminStoragePage({ page = 1 }: { page?: number }) {
  const { data: storage, isPending, isError, refetch } = useSystemStorage();
  const {
    data: downloadPage,
    isPending: loadingDownloads,
    isError: downloadsError,
    refetch: refetchDownloads,
  } = useAdminDownloads((page - 1) * PAGE_SIZE);
  const downloads = downloadPage?.items ?? [];
  const deleteDownload = useDeleteAdminDownload();
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<AdminDownloadResponse | null>(null);

  if (isPending) {
    return (
      <AdminPageLayout title={strings.admin.storage.title} body={strings.admin.overview.storageBody}>
        <PageSkeleton shape="dashboard" />
      </AdminPageLayout>
    );
  }

  if (isError) {
    return (
      <AdminPageLayout title={strings.admin.storage.title} body={strings.admin.overview.storageBody}>
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      </AdminPageLayout>
    );
  }

  const totalBytes = storage.total_present_bytes;
  const dataDir = storage.data_dir;
  const dataDirUsedPct = dataDir && dataDir.total_bytes > 0 ? (dataDir.used_bytes / dataDir.total_bytes) * 100 : 0;

  return (
    <AdminPageLayout title={strings.admin.storage.title} body={strings.admin.overview.storageBody}>
      <Banner variant="neutral">{strings.admin.storageReal.migrationNote}</Banner>

      <div className="mt-4 grid gap-6 lg:grid-cols-2">
        <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
          <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.storageReal.perLibrary}</h2>
          <ul className="mt-4 space-y-4">
            {storage.libraries.map((library) => {
              const pct = totalBytes > 0 ? (library.present_bytes / totalBytes) * 100 : 0;
              return (
                <li key={library.library_id}>
                  <div className="flex items-baseline justify-between text-sm">
                    <span className="text-on-surface">{library.name}</span>
                    <span className="text-numeral-data text-on-surface-variant">{formatBytes(library.present_bytes)}</span>
                  </div>
                  <Progress value={pct} className="mt-2" variant={pct > 90 ? "destructive" : "accent"} />
                  <p className="mt-1 flex flex-wrap gap-x-3 gap-y-1 text-xs text-on-surface-variant">
                    <span>{strings.admin.storageReal.presentBytesLabel(formatBytes(library.present_bytes))}</span>
                    <span>{strings.admin.storageReal.missingLabel(library.missing_count)}</span>
                  </p>
                </li>
              );
            })}
          </ul>
        </section>

        <div className="space-y-6">
          {dataDir && (
            <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
              <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.storageReal.dataDir}</h2>
              <p dir="ltr" className="mt-1 text-xs text-on-surface-variant">{dataDir.path}</p>
              <div className="mt-3 flex items-baseline justify-between">
                <span className="text-headline-lg font-headline-lg text-on-surface">{formatBytes(dataDir.used_bytes)}</span>
                <span className="text-label-md text-on-surface-variant">
                  {strings.admin.storageReal.freeLabel(formatBytes(dataDir.free_bytes))}
                </span>
              </div>
              <Progress value={dataDirUsedPct} className="mt-3 h-2.5" variant={dataDirUsedPct > 90 ? "destructive" : "accent"} />
            </section>
          )}

          <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
            <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.storageReal.cache}</h2>
            <ul className="mt-4 space-y-3">
              {storage.caches.map((cache) => (
                <li key={cache.name} className="flex items-center justify-between gap-4 text-sm">
                  <span className="flex min-w-0 items-center gap-1.5">
                    <span className="text-on-surface">{cacheLabel(cache.name)}</span>
                    <Tooltip content={cacheHint(cache.name)} side="top">
                      <button
                        type="button"
                        aria-label={`${cacheLabel(cache.name)}: ${cacheHint(cache.name)}`}
                        className="shrink-0 rounded-full p-0.5 text-on-surface-variant transition-colors hover:text-accent-sea-glass"
                      >
                        <Info className="h-3.5 w-3.5" aria-hidden="true" />
                      </button>
                    </Tooltip>
                    <span dir="ltr" className="block truncate text-xs text-on-surface-variant">{cache.path}</span>
                  </span>
                  <span className="text-numeral-data text-on-surface-variant">{formatBytes(cache.bytes)}</span>
                </li>
              ))}
            </ul>
          </section>
        </div>
      </div>

      <section className="mt-6">
        <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.storageReal.downloads}</h2>
        {loadingDownloads ? <p role="status">{strings.common.loading}</p> : downloadsError ? (
          <div className="mt-3 flex items-center gap-3 rounded-xl border border-outline-variant/30 bg-surface-container px-4 py-3">
            <span className="text-sm text-on-surface-variant">{strings.common.unknownError}</span>
            <Button variant="outline" size="sm" onClick={() => void refetchDownloads()}>
              {strings.error.retry}
            </Button>
          </div>
        ) : downloads.length === 0 ? (
          <EmptyState title={strings.admin.storageReal.noDownloads} />
        ) : (
          <Table className="mt-3">
            <TableHeader>
              <TableRow>
                <TableHead>{strings.admin.storageReal.size}</TableHead>
                <TableHead>{strings.admin.storageReal.status}</TableHead>
                <TableHead>{strings.admin.storageReal.user}</TableHead>
                <TableHead>{strings.admin.storageReal.expires}</TableHead>
                <TableHead>
                  <span className="sr-only">{strings.admin.storageReal.deleteDownload}</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {downloads.map((download) => (
                <DownloadRow
                  key={download.id}
                  download={download}
                  onDelete={() => {
                    setDeleteError(null);
                    setDeleteTarget(download);
                  }}
                  deleting={deleteDownload.isPending}
                />
              ))}
            </TableBody>
          </Table>
        )}
        <PageLinks to="/admin/storage" page={page} hasMore={downloadPage?.has_more ?? false} />
        {deleteError && (
          <p role="alert" className="mt-2 text-sm text-error">
            {deleteError}
          </p>
        )}
      </section>

      <ConfirmDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={strings.admin.storageReal.deleteDownloadTitle(deleteTarget?.title ?? "")}
        description={strings.admin.storageReal.deleteDownloadBody(deleteTarget?.username ?? "")}
        confirmLabel={strings.admin.storageReal.deleteDownload}
        busyLabel={strings.admin.storageReal.deletingDownload}
        busy={deleteDownload.isPending}
        error={deleteError !== null}
        errorMessage={deleteError ?? undefined}
        onConfirm={() => {
          if (!deleteTarget) return;
          setDeleteError(null);
          deleteDownload.mutate(deleteTarget.id, {
            onError: (err) =>
              setDeleteError(isApiError(err) ? apiErrorMessage(err) : strings.common.unknownError),
            onSettled: () => setDeleteTarget(null),
          });
        }}
      />
    </AdminPageLayout>
  );
}

function DownloadRow({ download, onDelete, deleting }: { download: AdminDownloadResponse; onDelete: () => void; deleting: boolean }) {
  return (
    <TableRow>
      <TableCell>
        <span className="block text-on-surface">{download.title}</span>
        <span className="block text-xs text-on-surface-variant">
          {download.size != null
            ? formatBytes(download.size)
            : strings.downloads.estimated(formatBytes(download.estimated_bytes))}
        </span>
      </TableCell>
      <TableCell>
        <Badge variant={DOWNLOAD_STATUS_TONE[download.status] ?? "muted"} dot>
          {localizedLabel(strings.downloads.statusLabels, download.status)}
        </Badge>
      </TableCell>
      <TableCell>{download.username}</TableCell>
      <TableCell>
        <span className="flex items-center gap-2">
          {download.expires_at != null
            ? formatRelativeTime(download.expires_at)
            : strings.admin.storageReal.never}
          {download.status === "ready" && !download.file_exists && (
            <Badge variant="destructive">{strings.admin.storageReal.fileMissing}</Badge>
          )}
        </span>
      </TableCell>
      <TableCell className="text-end">
        <Button variant="outline" size="sm" onClick={onDelete} disabled={deleting}>
          {strings.admin.storageReal.deleteDownload}
        </Button>
      </TableCell>
    </TableRow>
  );
}

/** Capitalised label for a backend cache key; unknown future keys fall back to a title-cased name. */
function cacheLabel(name: string): string {
  const labels = strings.admin.storageReal.cacheLabels;
  if (name in labels) return labels[name as keyof typeof labels];
  return name.charAt(0).toUpperCase() + name.slice(1);
}

function cacheHint(name: string): string {
  const hints = strings.admin.storageReal.cacheHints;
  if (name in hints) return hints[name as keyof typeof hints];
  return strings.admin.storageReal.cacheHintFallback(name);
}
