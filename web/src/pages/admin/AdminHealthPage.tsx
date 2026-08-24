import { CircleCheck, FolderSearch, RefreshCw, RotateCw, Trash2, Wrench } from "lucide-react";
import { useState } from "react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { ResolveMetadataDialog } from "@/components/admin/ResolveMetadataDialog";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { useEnrichShow, useHealth, useRemoveHealthItem } from "@/hooks/use-health";
import { isApiError } from "@/lib/api";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type HealthItemResponse = components["schemas"]["HealthItemResponse"];
type MetadataHealthItemResponse = components["schemas"]["MetadataHealthItemResponse"];

/** A resolvable item — one of the health page's media-item buckets (needs
 *  review or missing metadata), whose metadata the admin can fix manually. */
interface ResolvableItem {
  id: string;
  label: string;
}

/** Media health check — needs review, missing files, and missing metadata
 *  (media items / TV shows). "Refresh" refetches the report; removals,
 *  manual metadata resolves, and show enrichment route through the API and
 *  invalidate it. */
export function AdminHealthPage() {
  const { data, isPending, isError, refetch } = useHealth();
  const removeItem = useRemoveHealthItem();
  const enrichShow = useEnrichShow();
  const [actionError, setActionError] = useState<string | null>(null);
  const [resolveTarget, setResolveTarget] = useState<ResolvableItem | null>(null);
  // The show id currently mid-enrich — its row shows the busy "Enriching…"
  // state (the mutate is global `isPending`, so we track which row is active).
  const [enrichingShowId, setEnrichingShowId] = useState<string | null>(null);

  const pending = isPending || removeItem.isPending || enrichShow.isPending;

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
            <div className="mt-4 grid gap-4 lg:grid-cols-3">
              <MetadataBucket
                title={strings.admin.healthReal.metadataItems}
                group={data.needs_review.items}
                actionLabel={strings.admin.healthReal.fixMetadata}
                onAction={(entry) => setResolveTarget({ id: entry.id, label: entry.title })}
              />
              <MetadataBucket
                title={strings.admin.healthReal.metadataShows}
                group={data.needs_review.shows}
                actionLabel={strings.admin.healthReal.enrichShow}
                actionIcon="enrich"
                busyShowId={enrichingShowId}
                onAction={(entry) => {
                  setEnrichingShowId(entry.id);
                  setActionError(null);
                  enrichShow.mutate(entry.id, {
                    onError: (err) =>
                      setActionError(
                        isApiError(err) ? err.message : strings.common.unknownError,
                      ),
                    onSettled: () => setEnrichingShowId(null),
                  });
                }}
              />
            </div>
          </section>

          <section aria-label={strings.admin.healthReal.fallback}>
            <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.healthReal.fallback}</h2>
            <p className="mt-0.5 text-sm text-on-surface-variant">{strings.admin.healthReal.fallbackBody}</p>
            <div className="mt-4 grid gap-4 lg:grid-cols-3">
              <MetadataBucket
                title={strings.admin.healthReal.metadataItems}
                group={data.fallback.items}
                actionLabel={strings.admin.healthReal.fixMetadata}
                onAction={(entry) => setResolveTarget({ id: entry.id, label: entry.title })}
              />
              <MetadataBucket
                title={strings.admin.healthReal.metadataShows}
                group={data.fallback.shows}
                actionLabel={strings.admin.healthReal.enrichShow}
                actionIcon="enrich"
                busyShowId={enrichingShowId}
                onAction={(entry) => {
                  setEnrichingShowId(entry.id);
                  setActionError(null);
                  enrichShow.mutate(entry.id, {
                    onError: (err) =>
                      setActionError(
                        isApiError(err) ? err.message : strings.common.unknownError,
                      ),
                    onSettled: () => setEnrichingShowId(null),
                  });
                }}
              />
            </div>
          </section>

          <HealthBucket
            title={strings.admin.healthReal.missing}
            body={strings.admin.healthReal.missingBody}
            items={data.missing.items}
            actionLabel={strings.admin.healthReal.remove}
            actionIcon="remove"
            busy={removeItem.isPending}
            onAction={(item) =>
              removeItem.mutate(item.id, {
                onError: (err) =>
                  setActionError(isApiError(err) ? err.message : strings.common.unknownError),
              })
            }
          />

          <section aria-label={strings.admin.healthReal.missingMetadata}>
            <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.healthReal.missingMetadata}</h2>
            <p className="mt-0.5 text-sm text-on-surface-variant">{strings.admin.healthReal.missingMetadataBody}</p>

            <div className="mt-4 grid gap-4 lg:grid-cols-3">
              <MetadataBucket
                title={strings.admin.healthReal.metadataItems}
                group={data.missing_metadata.items}
                actionLabel={strings.admin.healthReal.fixMetadata}
                onAction={(entry) => setResolveTarget({ id: entry.id, label: entry.title })}
              />
              <MetadataBucket
                title={strings.admin.healthReal.metadataShows}
                group={data.missing_metadata.shows}
                actionLabel={strings.admin.healthReal.enrichShow}
                actionIcon="enrich"
                busyShowId={enrichingShowId}
                onAction={(entry) => {
                  setEnrichingShowId(entry.id);
                  setActionError(null);
                  enrichShow.mutate(entry.id, {
                    onError: (err) =>
                      setActionError(
                        isApiError(err) ? err.message : strings.common.unknownError,
                      ),
                    onSettled: () => setEnrichingShowId(null),
                  });
                }}
              />
            </div>
          </section>

          <p className="text-xs text-on-surface-variant">{strings.admin.healthReal.note}</p>
        </div>
      )}

      {resolveTarget !== null && (
        <ResolveMetadataDialog item={resolveTarget} onClose={() => setResolveTarget(null)} />
      )}
    </AdminPageLayout>
  );
}

/** One health bucket (needs-review / missing) with one action per item. */
function HealthBucket({
  title,
  body,
  items,
  actionLabel,
  actionIcon,
  busy,
  onAction,
}: {
  title: string;
  body: string;
  items: HealthItemResponse[];
  actionLabel: string;
  actionIcon: "fix" | "remove";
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
                {actionIcon === "fix" ? (
                  <Wrench className="h-4 w-4" aria-hidden="true" />
                ) : (
                  <Trash2 className="h-4 w-4" aria-hidden="true" />
                )}
                {actionLabel}
              </Button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** One missing-metadata subgroup card (media items / TV shows). Media items
 *  get a manual-resolve action; TV shows get an "enrich" action that enqueues
 *  the show + its missing seasons/episodes through the enrichment pool. The
 *  row currently mid-enrich (matching `busyShowId`) renders a disabled
 *  "Enriching…" button. */
function MetadataBucket({
  title,
  group,
  actionLabel,
  actionIcon = "fix",
  busyShowId = null,
  onAction,
}: {
  title: string;
  group: { count: number; items: MetadataHealthItemResponse[] };
  actionLabel?: string;
  actionIcon?: "fix" | "enrich";
  busyShowId?: string | null;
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
          {group.items.map((entry) => {
            // While any show is mid-enrich, every enrich button is disabled to
            // prevent a second overlapping fire (the mutation is single-flight);
            // only the specific busy row shows the "Enriching…" label.
            const enrichInFlight = busyShowId !== null;
            const rowBusy = actionIcon === "enrich" && entry.id === busyShowId;
            return (
              <li key={entry.id} className="flex items-center justify-between gap-2">
                <span className="min-w-0 truncate text-sm text-on-surface">{entry.title}</span>
                {actionLabel !== undefined && onAction !== undefined && (
                  <Button
                    variant="ghost"
                    size="sm"
                    className="shrink-0 gap-1"
                    disabled={actionIcon === "enrich" && enrichInFlight}
                    onClick={() => onAction(entry)}
                  >
                    {actionIcon === "enrich" ? (
                      <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                    ) : (
                      <Wrench className="h-3.5 w-3.5" aria-hidden="true" />
                    )}
                    {rowBusy ? strings.admin.healthReal.enrichingShow : actionLabel}
                  </Button>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
