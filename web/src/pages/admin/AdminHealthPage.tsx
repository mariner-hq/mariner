import { CircleCheck, RotateCw, TriangleAlert, Trash2 } from "lucide-react";
import { useState } from "react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { useEnrichItem } from "@/hooks/use-enrich-item";
import { useHealth, useRemoveHealthItem } from "@/hooks/use-health";
import { isApiError } from "@/lib/api";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type HealthItemResponse = components["schemas"]["HealthItemResponse"];
type LibraryPipelineStatusResponse = components["schemas"]["LibraryPipelineStatusResponse"];

/** Media health check — missing/needs-review items and per-library pipeline
 *  status, straight from the admin health report (12). "Run check" refetches
 *  the report; removals and retries route through the API and invalidate it. */
export function AdminHealthPage() {
  const { data, isPending, isError, refetch } = useHealth();
  const removeItem = useRemoveHealthItem();
  const enrichItem = useEnrichItem();
  const [actionError, setActionError] = useState<string | null>(null);

  return (
    <AdminPageLayout
      title={strings.admin.healthReal.title}
      body={strings.settings.healthBody}
      actions={
        <Button variant="accent" onClick={() => void refetch()}>
          {strings.admin.healthReal.runCheck}
        </Button>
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
      ) : (
        <div className="space-y-6">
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
                <TriangleAlert className="h-5 w-5 text-error" aria-hidden="true" />
              )}
              {data.summary === "ok" ? strings.admin.healthReal.ok : strings.admin.healthReal.attention}
            </p>
            <p className="text-sm text-on-surface-variant">
              {strings.admin.healthReal.checkedAt} {formatRelativeTime(data.checked_at)}
            </p>
          </div>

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

          <HealthBucket
            title={strings.admin.healthReal.needsReview}
            body={strings.admin.healthReal.needsReviewBody}
            items={data.needs_review.items}
            actionLabel={strings.admin.healthReal.retry}
            actionIcon="retry"
            busy={enrichItem.isPending}
            onAction={(item) =>
              enrichItem.mutate(item.id, {
                onError: (err) =>
                  setActionError(isApiError(err) ? err.message : strings.common.unknownError),
              })
            }
          />

          <section aria-label={strings.admin.healthReal.pipeline}>
            <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.healthReal.pipeline}</h2>
            <ul className="mt-2 space-y-2">
              {data.libraries.map((library) => (
                <PipelineRow key={library.library_id} library={library} />
              ))}
            </ul>
          </section>

          <p className="text-xs text-on-surface-variant">{strings.admin.healthReal.note}</p>
        </div>
      )}
    </AdminPageLayout>
  );
}

/** One health bucket (missing / needs-review) with one action per item. */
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
  actionIcon: "retry" | "remove";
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
                {actionIcon === "retry" ? (
                  <RotateCw className="h-4 w-4" aria-hidden="true" />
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

/** One library's pipeline line: scan/enrichment/probe status tokens with their
 *  terminal counters. The tokens are server values rendered as-is. */
function PipelineRow({ library }: { library: LibraryPipelineStatusResponse }) {
  const enrichment = `${library.enrichment_done}/${library.enrichment_total}`;
  const probe = `${library.probe_done}/${library.probe_total}`;
  return (
    <li className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-xl border border-outline-variant/30 bg-surface-container px-4 py-3">
      <span className="font-medium text-on-surface">{library.name}</span>
      <Badge variant={library.scan_status === "scanning" ? "accent" : "muted"}>{library.scan_status}</Badge>
      <Badge variant={library.enrichment_status === "running" ? "accent" : "muted"}>
        {library.enrichment_status} · {enrichment}
      </Badge>
      <Badge variant={library.probe_status === "running" ? "accent" : "muted"}>
        {library.probe_status} · {probe}
      </Badge>
    </li>
  );
}
