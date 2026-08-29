import { CircleCheck, FolderSearch, RotateCw, Trash2, Wrench } from "lucide-react";
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { ResolveMetadataDialog } from "@/components/admin/ResolveMetadataDialog";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { useHealth, useNeedsReviewPage, useRemoveHealthItem } from "@/hooks/use-health";
import { isApiError } from "@/lib/api";
import { formatRelativeTime } from "@/lib/format";
import { healthKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type HealthItemResponse = components["schemas"]["HealthItemResponse"];

/** A resolvable item — one of the health page's movie rows or TV-show rows,
 *  whose metadata the admin can fix manually. `kind` routes the resolve
 *  dialog to the item vs show backend endpoints. */
interface ResolvableItem {
  id: string;
  label: string;
  kind: "item" | "show";
  libraryType?: "movie" | "tv" | "music";
}

/** Media health check — the unified "Needs review" section (movies + TV
 *  shows columns, both paginated), and missing files. "Refresh" refetches the
 *  report; removals and manual metadata resolves route through the API. */
export function AdminHealthPage() {
  const { data, isPending, isError, refetch } = useHealth();
  const removeItem = useRemoveHealthItem();
  const queryClient = useQueryClient();
  const [actionError, setActionError] = useState<string | null>(null);
  const [resolveTarget, setResolveTarget] = useState<ResolvableItem | null>(null);

  const pending = isPending || removeItem.isPending;

  // Refresh the summary + missing bucket AND both needs-review columns (the
  // columns own their query keys under the same health root).
  function refresh() {
    void queryClient.invalidateQueries({ queryKey: healthKeys.all });
  }

  return (
    <AdminPageLayout
      title={strings.admin.healthReal.title}
      body={strings.settings.healthBody}
      actions={
        <Button variant="accent" onClick={refresh} disabled={pending}>
          {strings.admin.healthReal.runCheck}
        </Button>
      }
    >
      {isPending ? (
        <PageSkeleton shape="list" />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : (
        <div className="space-y-8">
          {actionError && (
            <p role="alert" className="text-sm text-error">
              {actionError}
            </p>
          )}
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-xl border border-outline-variant/30 bg-surface-container p-4">
            <p className="flex items-center gap-2 font-medium text-on-surface">
              {data.summary === "ok" ? (
                <CircleCheck className="h-5 w-5 text-tertiary" aria-hidden="true" />
              ) : (
                <RotateCw className="h-5 w-5 text-error" aria-hidden="true" />
              )}
              {data.summary === "ok" ? strings.admin.healthReal.ok : strings.admin.healthReal.attention}
            </p>
            <p className="text-sm text-on-surface-variant">
              {strings.admin.healthReal.checkedAt} {formatRelativeTime(data.checked_at)}
            </p>
          </div>

          {/* One needs-review section — movies and TV shows side by side.
              The old needs-review / unresolved-metadata split is gone: every
              entry that ends in the manual rematch modal lives here, split by
              library type with real pagination. */}
          <section aria-label={strings.admin.healthReal.needsReview}>
            <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.healthReal.needsReview}</h2>
            <p className="mt-0.5 text-sm text-on-surface-variant">{strings.admin.healthReal.needsReviewBody}</p>
            <div className="mt-4 grid gap-4 lg:grid-cols-2">
              <NeedsReviewColumn
                type="movie"
                onResolve={(entry) =>
                  setResolveTarget({ id: entry.id, label: entry.title, kind: "item", libraryType: "movie" })
                }
              />
              <NeedsReviewColumn
                type="tv"
                onResolve={(entry) => setResolveTarget({ id: entry.id, label: entry.title, kind: "show" })}
              />
            </div>
          </section>

          <HealthBucket
            title={strings.admin.healthReal.missing}
            body={strings.admin.healthReal.missingBody}
            items={data.missing.items}
            actionLabel={strings.admin.healthReal.remove}
            busy={removeItem.isPending}
            onAction={(item) =>
              removeItem.mutate(item.id, {
                onError: (err) =>
                  setActionError(isApiError(err) ? err.message : strings.common.unknownError),
              })
            }
          />

          <p className="text-xs text-on-surface-variant">{strings.admin.healthReal.note}</p>
        </div>
      )}

      {resolveTarget !== null && (
        <ResolveMetadataDialog item={resolveTarget} onClose={() => setResolveTarget(null)} />
      )}
    </AdminPageLayout>
  );
}

/** One needs-review column (Movies | TV Shows). Each column pages its own
 *  list; rows open the manual-resolve dialog. */
function NeedsReviewColumn({
  type,
  onResolve,
}: {
  type: "movie" | "tv";
  onResolve: (entry: NeedsReviewRow) => void;
}) {
  const [page, setPage] = useState(1);
  const { data, isPending, isError } = useNeedsReviewPage(type, page);
  const title = type === "movie" ? strings.admin.healthReal.moviesColumn : strings.admin.healthReal.tvShowsColumn;
  const total = data?.total ?? 0;
  const totalPages = data ? Math.max(1, Math.ceil(data.total / data.limit)) : 1;
  const rows: NeedsReviewRow[] =
    type === "movie"
      ? (data?.items ?? []).map((item) => ({ ...item, unassigned_extras: 0 }))
      : (data?.shows ?? []).map((show) => ({
          id: show.id,
          title: show.title,
          path: null,
          media_type: "tv",
          reason: show.reason,
          bucket: null,
          unassigned_extras: show.unassigned_extras,
        }));
  const empty = !isPending && !isError && rows.length === 0;

  return (
    <div className="flex flex-col rounded-xl border border-outline-variant/30 bg-surface-container p-4">
      <div className="flex items-center justify-between gap-2">
        <h3 className="flex items-center gap-1.5 text-sm font-medium text-on-surface">
          <FolderSearch className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />
          {title}
        </h3>
        <Badge variant="muted">{isPending ? "…" : total}</Badge>
      </div>

      {isPending ? (
        <p className="mt-3 rounded-lg border border-dashed border-outline-variant px-3 py-2 text-sm text-on-surface-variant">
          {strings.common.loading}
        </p>
      ) : isError ? (
        <p className="mt-3 rounded-lg border border-dashed border-outline-variant px-3 py-2 text-sm text-on-surface-variant">
          {strings.error.generic}
        </p>
      ) : empty ? (
        <p className="mt-3 rounded-lg border border-dashed border-outline-variant px-3 py-2 text-sm text-on-surface-variant">
          {strings.admin.healthReal.empty}
        </p>
      ) : (
        <>
          <ul className="mt-3 space-y-1.5">
            {rows.map((entry) => (
              <li key={entry.id} className="flex items-center justify-between gap-2">
                <div className="min-w-0">
                  <p className="truncate text-sm text-on-surface" title={entry.path ?? entry.title}>
                    {entry.path ?? entry.title}
                  </p>
                  {entry.path !== null && entry.title !== entry.path && (
                    <p className="truncate text-xs text-on-surface-variant" title={entry.title}>
                      {entry.title}
                    </p>
                  )}
                  <div className="flex flex-wrap items-center gap-1.5">
                    {entry.path === null && entry.reason !== undefined && entry.reason !== null && (
                      <p className="truncate text-xs text-on-surface-variant" title={entry.reason}>
                        {entry.reason}
                      </p>
                    )}
                    {type === "movie" && entry.bucket !== undefined && entry.bucket !== null && (
                      <Badge variant="muted">{bucketLabel(entry.bucket)}</Badge>
                    )}
                    {type === "tv" && entry.unassigned_extras !== undefined && entry.unassigned_extras > 0 && (
                      <Badge variant="muted">{strings.admin.healthReal.extrasBadge(entry.unassigned_extras)}</Badge>
                    )}
                  </div>
                </div>
                <Button variant="ghost" size="sm" className="shrink-0 gap-1" onClick={() => onResolve(entry)}>
                  <Wrench className="h-3.5 w-3.5" aria-hidden="true" />
                  {strings.admin.healthReal.fixMetadata}
                </Button>
              </li>
            ))}
          </ul>

          {type === "tv" && data.orphan_extras > 0 && (
            <p className="mt-3 text-xs text-on-surface-variant">{strings.admin.healthReal.orphanExtras(data.orphan_extras)}</p>
          )}

          {totalPages > 1 && (
            <div className="mt-3 flex items-center justify-between gap-2 border-t border-outline-variant/20 pt-3">
              <Button
                variant="outline"
                size="sm"
                disabled={page <= 1}
                onClick={() => setPage((p) => Math.max(1, p - 1))}
              >
                {strings.admin.healthReal.prevPage}
              </Button>
              <span className="text-label-md text-on-surface-variant">
                {strings.admin.healthReal.pageLabel(page, totalPages)}
              </span>
              <Button
                variant="outline"
                size="sm"
                disabled={page >= totalPages}
                onClick={() => setPage((p) => p + 1)}
              >
                {strings.admin.healthReal.nextPage}
              </Button>
            </div>
          )}
        </>
      )}
    </div>
  );
}

/** One row in a needs-review column — a movie item (with its bucket badge) or
 *  a TV-show rollup (with the extras badge). */
interface NeedsReviewRow {
  id: string;
  title: string;
  path?: string | null;
  media_type: string;
  reason?: string | null;
  bucket?: string | null;
  unassigned_extras?: number;
}

/** Human label for a movie row's bucket reason. */
function bucketLabel(bucket: string): string {
  switch (bucket) {
    case "needs_review":
      return strings.admin.healthReal.bucketNeedsReview;
    case "fallback":
      return strings.admin.healthReal.bucketFallback;
    default:
      return strings.admin.healthReal.bucketMissing;
  }
}

/** One health bucket (missing files) with one action per item. */
function HealthBucket({
  title,
  body,
  items,
  actionLabel,
  busy,
  onAction,
}: {
  title: string;
  body: string;
  items: HealthItemResponse[];
  actionLabel: string;
  busy: boolean;
  onAction: (item: HealthItemResponse) => void;
}) {
  return (
    <section aria-label={title}>
      <h2 className="text-headline-md font-headline-md text-on-surface">{title}</h2>
      <p className="mt-0.5 text-sm text-on-surface-variant">{body}</p>
      {items.length === 0 ? (
        <p className="mt-2 rounded-xl border border-dashed border-outline-variant px-4 py-3 text-sm text-on-surface-variant">
          {strings.admin.healthReal.empty}
        </p>
      ) : (
        <ul className="mt-2 space-y-2">
          {items.map((item) => (
            <li key={item.id} className="flex items-center justify-between gap-3 rounded-xl border border-outline-variant/30 bg-surface-container p-4">
              <div className="min-w-0">
                <p className="truncate text-sm font-medium text-on-surface">{item.title ?? item.path}</p>
                <p className="truncate text-xs text-on-surface-variant">{item.path}</p>
              </div>
              <Button variant="outline" size="sm" className="shrink-0 gap-1.5" disabled={busy} onClick={() => onAction(item)}>
                <Trash2 className="h-4 w-4" aria-hidden="true" />
                {actionLabel}
              </Button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
