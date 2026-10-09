import { Download, Trash2 } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Skeleton } from "@/components/ui/Skeleton";
import { useDeleteDownload, useDownloads } from "@/hooks/use-downloads";
import { formatBytes, formatDate } from "@/lib/format";
import { strings } from "@/lib/strings";

/**
 * Downloads manager — the user's offline copies, with the quality and expiry
 * the server recorded. A finished download is a cached file; delete removes
 * both the row and the file.
 */
export function DownloadsPage() {
  const { data: downloads = [], isLoading, isError, refetch } = useDownloads();
  const deleteDownload = useDeleteDownload();

  return (
    <div className="mx-auto max-w-2xl py-4">
      <div className="mb-8 border-b border-outline-variant/30 pb-4">
        <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">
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
              {strings.downloads.retry}
            </Button>
          }
        />
      ) : downloads.length === 0 ? (
        <EmptyState title={strings.downloads.emptyTitle} body={strings.downloads.emptyBody} />
      ) : (
        <ul className="space-y-3">
          {downloads.map((download) => (
            <li
              key={download.id}
              className="rounded-xl border border-outline-variant/30 bg-surface-container p-4"
            >
              <div className="flex items-center justify-between gap-4">
                <div className="flex min-w-0 items-center gap-3">
                  <Download className="h-5 w-5 shrink-0 text-on-surface-variant" aria-hidden="true" />
                  <div className="min-w-0">
                    <p className="truncate font-medium text-on-surface">{download.title}</p>
                    <p className="mt-0.5 text-label-md text-on-surface-variant">
                      {strings.downloads.metaLine(download.quality, formatBytes(download.sizeBytes))}
                      {strings.downloads.expiresOn(formatDate(download.expiresAt))}
                    </p>
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-2">
                  {download.subtitleTrackId != null && (
                    <Badge variant="accent">{strings.subtitles.heading}</Badge>
                  )}
                  <button
                    type="button"
                    aria-label={strings.downloads.deleteItem(download.title)}
                    onClick={() => deleteDownload.mutate(download.id)}
                    disabled={deleteDownload.isPending}
                    className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-error disabled:opacity-50"
                  >
                    <Trash2 className="h-4 w-4" aria-hidden="true" />
                  </button>
                </div>
              </div>
            </li>
          ))}
        </ul>
      )}

      {deleteDownload.isError && (
        <p role="alert" className="mt-4 text-label-md text-error">
          {strings.downloads.deleteFailed}
        </p>
      )}
    </div>
  );
}
