import { CircleCheck, FolderSearch, RotateCw, Trash2, Wrench } from "lucide-react";
import { useState } from "react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { ResolveMetadataDialog } from "@/components/admin/ResolveMetadataDialog";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { useHealth, useRemoveHealthItem } from "@/hooks/use-health";
import { isApiError } from "@/lib/api";
import { mergeGroups } from "@/lib/admin-health";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type HealthItemResponse = components["schemas"]["HealthItemResponse"];
type MetadataHealthItemResponse = components["schemas"]["MetadataHealthItemResponse"];
type MetadataHealthGroupResponse = components["schemas"]["MetadataHealthGroupResponse"];

/** A resolvable item — one of the health page's media-item/show buckets (needs
 *  review or unresolved metadata), whose metadata the admin can fix manually.
 *  `kind` routes the resolve dialog to the item vs show backend endpoints. */
interface ResolvableItem {
  id: string;
  label: string;
  kind: "item" | "show";
  libraryType?: "movie" | "tv" | "music";
}

/** Media health check — needs review, unresolved metadata (awaiting a match +
 *  missing metadata), and missing files. "Refresh" refetches the report;
 *  removals and manual metadata resolves route through the API. */
export function AdminHealthPage() {
  const { data, isPending, isError, refetch } = useHealth();
  const removeItem = useRemoveHealthItem();
  const [actionError, setActionError] = useState<string | null>(null);
  const [resolveTarget, setResolveTarget] = useState<ResolvableItem | null>(null);

  const pending = isPending || removeItem.isPending;

  return (
    <AdminPageLayout
      title={strings.admin.healthReal.title}
      body={strings.settings.healthBody}
      actions={
        <Button variant="accent" onClick={() => void refetch()} disabled={pending}>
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

          <section aria-label={strings.admin.healthReal.needsReview}>
            <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.healthReal.needsReview}</h2>
            <p className="mt-0.5 text-sm text-on-surface-variant">{strings.admin.healthReal.needsReviewBody}</p>
            <div className="mt-4 grid gap-4 lg:grid-cols-2">
              <MetadataBucket
                title={strings.admin.healthReal.metadataItems}
                group={data.needs_review.items}
                actionLabel={strings.admin.healthReal.fixMetadata}
                onAction={(entry) =>
                  setResolveTarget({
                    id: entry.id,
                    label: entry.title,
                    kind: "item",
                    libraryType: entry.media_type === "music" ? "music" : "movie",
                  })
                }
              />
              <MetadataBucket
                title={strings.admin.healthReal.metadataShows}
                group={data.needs_review.shows}
                actionLabel={strings.admin.healthReal.fixMetadata}
                onAction={(entry) => setResolveTarget({ id: entry.id, label: entry.title, kind: "show" })}
              />
            </div>
          </section>

          <section aria-label={strings.admin.healthReal.unresolvedMetadata}>
            <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.healthReal.unresolvedMetadata}</h2>
            <p className="mt-0.5 text-sm text-on-surface-variant">{strings.admin.healthReal.unresolvedMetadataBody}</p>
            <div className="mt-4 grid gap-4 lg:grid-cols-2">
              <MetadataBucket
                title={strings.admin.healthReal.metadataItems}
                group={mergeGroups(data.fallback.items, data.missing_metadata.items)}
                actionLabel={strings.admin.healthReal.fixMetadata}
                onAction={(entry) =>
                  setResolveTarget({
                    id: entry.id,
                    label: entry.title,
                    kind: "item",
                    libraryType: entry.media_type === "music" ? "music" : "movie",
                  })
                }
              />
              <MetadataBucket
                title={strings.admin.healthReal.metadataShows}
                group={mergeGroups(data.fallback.shows, data.missing_metadata.shows)}
                actionLabel={strings.admin.healthReal.fixMetadata}
                onAction={(entry) => setResolveTarget({ id: entry.id, label: entry.title, kind: "show" })}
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

/** One subgroup card (media items / TV shows) with a manual resolve ("Fix
 *  metadata") action per row. Both items AND shows use the same resolve dialog. */
function MetadataBucket({
  title,
  group,
  actionLabel,
  onAction,
}: {
  title: string;
  group: MetadataHealthGroupResponse;
  actionLabel?: string;
  onAction?: (entry: MetadataHealthItemResponse) => void;
}) {
  return (
    <div className="flex flex-col rounded-xl border border-outline-variant/30 bg-surface-container p-4">
      <div className="flex items-center justify-between gap-2">
        <h3 className="flex items-center gap-1.5 text-sm font-medium text-on-surface">
          <FolderSearch className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />
          {title}
        </h3>
        <Badge variant="muted">{group.count}</Badge>
      </div>
      {group.items.length === 0 ? (
        <p className="mt-3 rounded-lg border border-dashed border-outline-variant px-3 py-2 text-sm text-on-surface-variant">
          {strings.admin.healthReal.empty}
        </p>
      ) : (
        <ul className="mt-3 space-y-1.5">
          {group.items.map((entry) => (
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
                {entry.path === null && entry.reason !== undefined && entry.reason !== null && (
                  <p className="truncate text-xs text-on-surface-variant" title={entry.reason}>
                    {entry.reason}
                  </p>
                )}
              </div>
              {actionLabel !== undefined && onAction !== undefined && (
                <Button
                  variant="ghost"
                  size="sm"
                  className="shrink-0 gap-1"
                  onClick={() => onAction(entry)}
                >
                  <Wrench className="h-3.5 w-3.5" aria-hidden="true" />
                  {actionLabel}
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
