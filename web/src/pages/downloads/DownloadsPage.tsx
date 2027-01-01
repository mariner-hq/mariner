import { PAGE_SIZE } from "@/lib/list-page";
import { PageLinks } from "@/components/navigation/PageLinks";
import { Download, RotateCcw, Square, Trash2 } from "lucide-react";
import { useState } from "react";
import { Badge } from "@/components/ui/Badge";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { DOWNLOAD_STATUS_TONE } from "@/components/downloads/status";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Progress } from "@/components/ui/Progress";
import { Skeleton } from "@/components/ui/Skeleton";
import {
  useCancelDownload,
  useDeleteDownload,
  useDownloads,
  useRetryDownload,
  type DownloadRow,
} from "@/hooks/use-downloads";
import { formatBytes, formatDate } from "@/lib/format";
import { strings } from "@/lib/strings";

function isActive(row: DownloadRow): boolean {
  return row.status === "queued" || row.status === "waiting" || row.status === "preparing";
}

function DownloadRowItem({
  row,
  onCancel,
  onRetry,
  onDelete,
  busy,
}: {
  row: DownloadRow;
  onCancel: () => void;
  onRetry: () => void;
  onDelete: () => void;
  busy: boolean;
}) {
  const percent = row.progress?.percent ?? null;
  return (
    <li className="rounded-2xl border chrome-border bg-surface-container/80 p-5 transition-colors hover:bg-surface-container-high">
      <div className="flex items-start justify-between gap-4">
        <div className="flex min-w-0 items-start gap-3">
          <Download className="size-12 shrink-0 rounded-xl bg-accent-sea-glass/10 p-3 text-accent-sea-glass" aria-hidden="true" />
          <div className="min-w-0">
            <p className="truncate font-medium text-on-surface">{row.title}</p>
            <p className="mt-0.5 text-label-md text-on-surface-variant">
              {strings.downloads.metaLine(row.quality, row.format)}
              {row.sizeBytes != null
                ? ` · ${formatBytes(row.sizeBytes)}`
                : ` · ${strings.downloads.estimated(formatBytes(row.estimatedBytes))}`}
              {row.deviceLabel != null ? strings.downloads.deviceSuffix(row.deviceLabel) : ""}
              {row.status === "ready"
                ? row.expiresAt != null
                  ? strings.downloads.expiresOn(formatDate(row.expiresAt))
                  : strings.downloads.noExpiry
                : ""}
            </p>
            {row.status === "waiting" && (
              <p className="mt-1 text-label-md text-warning">
                {strings.downloads.waitingForPlayback}
              </p>
            )}
            {(row.status === "preparing" || row.status === "queued") && (
              <div className="mt-2 flex w-48 items-center gap-2">
                <Progress
                  value={percent ?? 0}
                  indeterminate={percent == null}
                  aria-label={strings.downloads.progressLabel}
                />
                <span className="w-10 shrink-0 text-end text-label-sm text-on-surface-variant">
                  {percent == null ? "" : `${Math.round(percent)}%`}
                </span>
              </div>
            )}
            {row.status === "failed" && row.error != null && (
              <p className="mt-1 text-label-md text-error">{row.error}</p>
            )}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <Badge variant={DOWNLOAD_STATUS_TONE[row.status] ?? "muted"}>
            {strings.downloads.statusLabels[row.status]}
          </Badge>
          {row.status === "ready" && (
            <Button asChild variant="outline" size="sm">
              <a href={`/api/v1/downloads/${row.id}/file`} download>
                {strings.downloads.save}
              </a>
            </Button>
          )}
          {isActive(row) && (
            <Button
              variant="outline"
              size="sm"
              className="gap-1"
              onClick={onCancel}
              disabled={busy}
            >
              <Square className="h-3.5 w-3.5" aria-hidden="true" />
              {strings.downloads.cancel}
            </Button>
          )}
          {(row.status === "failed" || row.status === "cancelled") && (
            <Button
              variant="outline"
              size="sm"
              className="gap-1"
              onClick={onRetry}
              disabled={busy}
            >
              <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
              {strings.downloads.retry}
            </Button>
          )}
          <button
            type="button"
            aria-label={strings.downloads.deleteItem(row.title)}
            onClick={onDelete}
            disabled={busy}
            className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-error disabled:opacity-50"
          >
            <Trash2 className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
      </div>
    </li>
  );
}

/** Downloads manager: prepared copies with live state, Save when ready, and
 *  cancel/retry for the job behind them. */
export function DownloadsPage({ page = 1 }: { page?: number }) {
  const { data, isLoading, isError, refetch } = useDownloads((page - 1) * PAGE_SIZE);
  const downloads = data?.items ?? [];
  const deleteDownload = useDeleteDownload();
  const cancelDownload = useCancelDownload();
  const retryDownload = useRetryDownload();
  const [deleteTarget, setDeleteTarget] = useState<DownloadRow | null>(null);
  const busy =
    deleteDownload.isPending || cancelDownload.isPending || retryDownload.isPending;

  return (
    <div className="py-4">
      <div className="mb-8">
        <h1 className="browse-title text-on-surface">
          {strings.downloads.title}
        </h1>
        <p className="mt-2 text-body-md text-on-surface-variant">{strings.downloads.body}</p>
      </div>

      {isLoading ? (
        <div className="space-y-3">
          <Skeleton className="h-20 w-full rounded-xl" />
          <Skeleton className="h-20 w-full rounded-xl" />
        </div>
      ) : isError ? (
        <ErrorState
          title={strings.downloads.downloadsFailed}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.downloads.retryLoad}
            </Button>
          }
        />
      ) : downloads.length === 0 ? (
        <EmptyState title={strings.downloads.emptyTitle} body={strings.downloads.emptyBody} />
      ) : (
        <ul className="space-y-3">
          {downloads.map((download) => (
            <DownloadRowItem
              key={download.id}
              row={download}
              busy={busy}
              onCancel={() => cancelDownload.mutate(download.id)}
              onRetry={() => retryDownload.mutate(download.id)}
              onDelete={() => setDeleteTarget(download)}
            />
          ))}
        </ul>
      )}

      <PageLinks to="/downloads" page={page} hasMore={data?.has_more ?? false} />
      {(cancelDownload.isError || retryDownload.isError) && (
        <p role="alert" className="mt-4 text-label-md text-error">
          {strings.downloads.actionFailed}
        </p>
      )}

      <ConfirmDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={strings.downloads.deleteTitle(deleteTarget?.title ?? "")}
        description={strings.downloads.deleteBody}
        confirmLabel={strings.downloads.delete}
        busyLabel={strings.downloads.deleting}
        busy={deleteDownload.isPending}
        error={deleteDownload.isError && deleteDownload.variables === deleteTarget?.id}
        errorMessage={strings.downloads.deleteFailed}
        onConfirm={() => {
          if (deleteTarget) {
            deleteDownload.mutate(deleteTarget.id, {
              onSuccess: () => setDeleteTarget(null),
            });
          }
        }}
      />
    </div>
  );
}
