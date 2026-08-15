import { useEffect, useState } from "react";
import { CheckCircle2, Pause, Play, Trash2 } from "lucide-react";
import { Progress } from "@/components/ui/Progress";
import { Badge } from "@/components/ui/Badge";
import { EmptyState } from "@/components/ui/EmptyState";
import { useDownloads } from "@/hooks/use-downloads";
import type { MockDownload } from "@/hooks/use-downloads";
import { formatBytes, formatDate } from "@/lib/format";
import { strings } from "@/lib/strings";

const STATUS_LABEL = {
  active: strings.downloads.active,
  paused: strings.downloads.paused,
  done: strings.downloads.done,
  failed: strings.downloads.failed,
} as const;

/** Downloads manager — offline cache with progress + actions (14). */
export function DownloadsPage() {
  const { data: downloads = [] } = useDownloads();
  // Editable-draft copy of the (mock) server rows: local pause/resume/cancel
  // mutations live here until the API swap routes them through the cache
  // (ADR-038: this copy intentionally represents the in-progress edits).
  const [state, setState] = useState(downloads);
  const [toast, setToast] = useState<string | null>(null);

  // Effect-owned toast timer: cleared on unmount and keyed on the toast value,
  // so two completions in a row can't race each other's timers.
  useEffect(() => {
    if (!toast) return;
    const timeout = window.setTimeout(() => setToast(null), 3_000);
    return () => window.clearTimeout(timeout);
  }, [toast]);

  function update(id: string, patch: Partial<MockDownload>) {
    // Toast decision reads the render snapshot — never call setState inside a
    // state updater (StrictMode double-invokes them; updaters must be pure).
    const entry = state.find((item) => item.id === id);
    setState((current) => current.map((item) => (item.id === id ? { ...item, ...patch } : item)));
    if (entry && patch.status === "done" && entry.status !== "done") setToast(strings.downloads.complete);
  }

  return (
    <div className="mx-auto max-w-2xl py-4">
      <div className="mb-8 border-b border-outline-variant/30 pb-4">
        <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{strings.downloads.title}</h1>
        <p className="mt-2 text-body-md text-on-surface-variant">{strings.downloads.body}</p>
      </div>

      {toast && (
        <div role="status" aria-live="polite" className="mb-4 flex items-center gap-2 rounded-lg border border-accent-sea-glass/40 bg-accent-sea-glass/10 px-4 py-3 text-sm text-accent-sea-glass">
          <CheckCircle2 className="h-4 w-4" aria-hidden="true" />
          {toast}
        </div>
      )}

      {state.length === 0 ? (
        <EmptyState className="min-h-0" title={strings.downloads.emptyTitle} body={strings.downloads.emptyBody} />
      ) : (
        <ul className="space-y-3">
          {state.map((download) => (
            <li key={download.id} className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
              <div className="flex items-center justify-between gap-4">
                <div className="min-w-0">
                  <p className="truncate font-medium text-on-surface">{download.title}</p>
                  <p className="mt-0.5 text-label-md text-on-surface-variant">
                    {strings.downloads.metaLine(download.quality, formatBytes(download.sizeBytes))}
                    {download.expiresAt && strings.downloads.expiresOn(formatDate(download.expiresAt))}
                  </p>
                </div>
                <div className="flex shrink-0 items-center gap-2">
                  <Badge variant={download.status === "done" ? "accent" : download.status === "failed" ? "destructive" : "muted"}>
                    {STATUS_LABEL[download.status]}
                  </Badge>
                  {download.status === "active" && (
                    <button
                      type="button"
                      aria-label={strings.downloads.pauseItem(download.title)}
                      onClick={() => update(download.id, { status: "paused" })}
                      className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-on-surface"
                    >
                      <Pause className="h-4 w-4" />
                    </button>
                  )}
                  {download.status === "paused" && (
                    <button
                      type="button"
                      aria-label={strings.downloads.resumeItem(download.title)}
                      onClick={() => update(download.id, { status: "active" })}
                      className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-on-surface"
                    >
                      <Play className="h-4 w-4" />
                    </button>
                  )}
                  <button
                    type="button"
                    aria-label={strings.downloads.cancelItem(download.title)}
                    onClick={() => setState((current) => current.filter((entry) => entry.id !== download.id))}
                    className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-error"
                  >
                    <Trash2 className="h-4 w-4" />
                  </button>
                </div>
              </div>
              {download.status !== "done" && (
                <div className="mt-3 flex items-center gap-3">
                  <Progress
                    value={download.progress}
                    variant={download.status === "failed" ? "destructive" : "accent"}
                    className="flex-1"
                  />
                  <span className="w-10 text-right text-numeral-data text-on-surface-variant">{download.progress}%</span>
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
