import { useState } from "react";
import { CopyX, TriangleAlert } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { useDuplicates, useRemoveDuplicateItem } from "@/hooks/use-duplicates";
import { isApiError } from "@/lib/api";
import { formatBytes, formatTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type DuplicateGroupResponse = components["schemas"]["DuplicateGroupResponse"];
type DuplicateItemResponse = components["schemas"]["DuplicateItemResponse"];

/**
 * Duplicate detection — same size + duration groups with keep/remove (11).
 *
 * Keep is a local dismissal only; Remove deletes the item through the API and
 * the invalidations refetch the groups. Groups have no server id, so the
 * dismissed set is keyed by the group's item-id set, which is stable across
 * refetches.
 */
export function AdminDuplicatesPage() {
  const { data: duplicates = [], isPending, isError, refetch } = useDuplicates();
  const removeItem = useRemoveDuplicateItem();
  const [kept, setKept] = useState<ReadonlySet<string>>(new Set());
  const [removeTarget, setRemoveTarget] = useState<DuplicateItemResponse | null>(null);
  const [removeError, setRemoveError] = useState<string | null>(null);

  const groupKey = (group: DuplicateGroupResponse) =>
    group.items
      .map((item) => item.id)
      .sort()
      .join("|");
  const visible = duplicates.filter((group) => !kept.has(groupKey(group)));

  return (
    <AdminPageLayout title={strings.admin.duplicates.title} body={strings.admin.overview.duplicatesBody}>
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
      ) : visible.length === 0 ? (
        <EmptyState className="min-h-0" title={strings.admin.duplicatesReal.empty} body={strings.admin.duplicatesReal.emptyBody} />
      ) : (
        <div className="space-y-4">
          {visible.map((group) => (
            <div key={groupKey(group)} className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-on-surface-variant">
                <span className="flex items-center gap-1.5">
                  <TriangleAlert className="h-4 w-4 text-tertiary" aria-hidden="true" />
                  {strings.admin.duplicatesReal.size} {formatBytes(group.size)}
                </span>
                <span>
                  {strings.admin.duplicatesReal.duration} {formatTime(group.duration_seconds)}
                </span>
                <Badge variant="muted">{strings.admin.duplicatesReal.items(group.item_count)}</Badge>
              </div>
              <ul className="mt-4 space-y-2">
                {group.items.map((item) => (
                  <li key={item.id} className="flex items-center justify-between gap-3 rounded-lg bg-surface-container-high px-3 py-2">
                    <div className="min-w-0">
                      <p className="truncate text-sm font-medium text-on-surface">{item.title ?? item.path}</p>
                      <p className="truncate text-xs text-on-surface-variant">
                        {item.library_name} · {item.path}
                      </p>
                    </div>
                    <Button
                      variant="destructive"
                      size="sm"
                      className="shrink-0 gap-1.5"
                      onClick={() => setRemoveTarget(item)}
                      disabled={removeItem.isPending}
                    >
                      <CopyX className="h-4 w-4" aria-hidden="true" />
                      {strings.admin.duplicatesReal.remove}
                    </Button>
                  </li>
                ))}
              </ul>
              <div className="mt-4">
                <Button variant="ghost" size="sm" onClick={() => setKept((current) => new Set(current).add(groupKey(group)))}>
                  {strings.admin.duplicatesReal.keep}
                </Button>
              </div>
            </div>
          ))}
        </div>
      )}

      <Dialog
        open={removeTarget !== null}
        onOpenChange={(open) => {
          if (!open) setRemoveTarget(null);
        }}
        title={strings.admin.duplicatesReal.removeTitle}
        description={strings.admin.duplicatesReal.removeBody}
      >
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => setRemoveTarget(null)}>
            {strings.common.cancel}
          </Button>
          <Button
            variant="destructive"
            disabled={removeItem.isPending}
            onClick={() => {
              if (!removeTarget) return;
              setRemoveError(null);
              removeItem.mutate(removeTarget.id, {
                onSuccess: () => setRemoveTarget(null),
                onError: (err) =>
                  setRemoveError(isApiError(err) ? err.message : strings.common.unknownError),
              });
            }}
          >
            {strings.admin.duplicatesReal.remove}
          </Button>
        </div>
        {removeError && (
          <p role="alert" className="text-sm text-error">
            {removeError}
          </p>
        )}
      </Dialog>
    </AdminPageLayout>
  );
}
