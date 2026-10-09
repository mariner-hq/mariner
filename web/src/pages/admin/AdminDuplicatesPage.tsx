import { useState } from "react";
import { TriangleAlert } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import {
  useDuplicates,
  useResolveDuplicates,
  useResolvedDuplicates,
  useUndoDuplicateResolution,
} from "@/hooks/use-duplicates";
import { isApiError } from "@/lib/api";
import { formatBytes, formatTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type DuplicateGroupResponse = components["schemas"]["DuplicateGroupResponse"];

const EMPTY_SELECTION: ReadonlySet<string> = new Set();

/** A human label for a resolved group key (`identity:<provider>:<id>` or
 *  `size:<size>:<duration>`) — never render the raw machine token. */
function humanizeGroupKey(groupKey: string): string {
  const parts = groupKey.split(":");
  if (parts[0] === "identity" && parts.length >= 3) {
    return `${parts[1]} · ${parts.slice(2).join(":")}`;
  }
  if (parts[0] === "size" && parts.length >= 3) {
    const size = Number(parts[1]);
    const duration = Number(parts[2]);
    const sizeLabel = Number.isFinite(size) ? formatBytes(size) : parts[1];
    const durationLabel = Number.isFinite(duration) ? formatTime(duration) : parts[2];
    return `${sizeLabel} · ${durationLabel}`;
  }
  return groupKey;
}

/**
 * Duplicate review — identity-first groups with a single persisted Resolve
 * action. Resolving (acknowledge or remove) dismisses the group for good; a
 * subtle Resolved section lets an admin undo. Removal never touches the file
 * on disk.
 */
export function AdminDuplicatesPage() {
  const { data: duplicates = [], isPending, isError, refetch } = useDuplicates();
  const {
    data: resolved = [],
    isPending: resolvedPending,
    isError: resolvedError,
  } = useResolvedDuplicates();
  const resolve = useResolveDuplicates();
  const undo = useUndoDuplicateResolution();

  const [selection, setSelection] = useState<Record<string, ReadonlySet<string>>>({});
  const [resolveTarget, setResolveTarget] = useState<DuplicateGroupResponse | null>(null);
  const [error, setError] = useState<string | null>(null);

  const selectedFor = (groupKey: string) => selection[groupKey] ?? EMPTY_SELECTION;

  const toggleItem = (groupKey: string, itemId: string) => {
    setSelection((prev) => {
      const next = new Set(prev[groupKey] ?? []);
      if (next.has(itemId)) {
        next.delete(itemId);
      } else {
        next.add(itemId);
      }
      return { ...prev, [groupKey]: next };
    });
  };

  const reasonLabel = (reason: string) => {
    switch (reason) {
      case "identity":
        return strings.admin.duplicatesReal.reasonIdentity;
      case "size_duration":
        return strings.admin.duplicatesReal.reasonSizeDuration;
      default:
        return reason;
    }
  };

  const submit = (action: "acknowledge" | "remove") => {
    if (!resolveTarget) return;
    setError(null);
    const groupKey = resolveTarget.group_key;
    const itemIds = action === "remove" ? [...selectedFor(groupKey)] : [];
    resolve.mutate(
      { groupKey, action, itemIds },
      {
        onSuccess: () => {
          setSelection((prev) => {
            const next = { ...prev };
            delete next[groupKey];
            return next;
          });
          setResolveTarget(null);
        },
        onError: (err) =>
          setError(isApiError(err) ? err.message : strings.common.unknownError),
      },
    );
  };

  const targetSelected = resolveTarget ? selectedFor(resolveTarget.group_key) : EMPTY_SELECTION;

  return (
    <AdminPageLayout title={strings.admin.duplicates.title} body={strings.admin.overview.duplicatesBody}>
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
        <div className="space-y-4">
          {duplicates.length === 0 && (
            <EmptyState title={strings.admin.duplicatesReal.empty} body={strings.admin.duplicatesReal.emptyBody} />
          )}
          {duplicates.map((group) => {
            const selected = selectedFor(group.group_key);
            return (
              <div
                key={group.group_key}
                className="rounded-xl border border-outline-variant/30 bg-surface-container p-5"
              >
                <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-on-surface-variant">
                  <span className="flex items-center gap-1.5">
                    <TriangleAlert className="h-4 w-4 text-tertiary" aria-hidden="true" />
                    {reasonLabel(group.reason)}
                  </span>
                  <span>
                    {strings.admin.duplicatesReal.size} {formatBytes(group.size)}
                  </span>
                  <span>
                    {strings.admin.duplicatesReal.duration} {formatTime(group.duration_seconds)}
                  </span>
                  <Badge variant="muted">{strings.admin.duplicatesReal.items(group.item_count)}</Badge>
                </div>
                <ul className="mt-4 space-y-2">
                  {group.items.map((item) => (
                    <li
                      key={item.id}
                      className="flex items-center justify-between gap-3 rounded-lg bg-surface-container-high px-3 py-2"
                    >
                      <div className="flex min-w-0 items-center gap-3">
                        <input
                          type="checkbox"
                          checked={selected.has(item.id)}
                          onChange={() => toggleItem(group.group_key, item.id)}
                          aria-label={item.title ?? item.path}
                          className="h-4 w-4 shrink-0 accent-accent-sea-glass"
                        />
                        <div className="min-w-0">
                          <p className="truncate text-sm font-medium text-on-surface">
                            {item.title ?? item.path}
                          </p>
                          <p className="truncate text-xs text-on-surface-variant">
                            {item.library_name} · {item.path}
                          </p>
                        </div>
                      </div>
                      <span className="shrink-0 text-xs text-on-surface-variant">{formatBytes(item.size)}</span>
                    </li>
                  ))}
                </ul>
                <div className="mt-4">
                  <Button variant="outline" size="sm" onClick={() => setResolveTarget(group)}>
                    {strings.admin.duplicatesReal.resolve}
                  </Button>
                </div>
              </div>
            );
          })}

          {(resolvedPending || resolvedError || resolved.length > 0) && (
            <details className="mt-6">
              <summary className="cursor-pointer text-sm text-on-surface-variant">
                {strings.admin.duplicatesReal.resolved}
                {!resolvedPending && !resolvedError ? ` (${resolved.length})` : ""}
              </summary>
              {resolvedPending ? (
                <p className="mt-2 text-xs text-on-surface-variant">{strings.common.loading}</p>
              ) : resolvedError ? (
                <p className="mt-2 text-xs text-error">{strings.error.generic}</p>
              ) : (
                <ul className="mt-2 space-y-1">
                  {resolved.map((entry) => (
                    <li
                      key={entry.group_key}
                      className="flex items-center justify-between gap-3 rounded-md px-1 py-1 text-xs text-on-surface-variant"
                    >
                      <span className="truncate">
                        {humanizeGroupKey(entry.group_key)}
                        {entry.resolved_by
                          ? ` · ${strings.admin.duplicatesReal.resolvedBy(entry.resolved_by)}`
                          : ""}
                      </span>
                      <button
                        type="button"
                        onClick={() => undo.mutate(entry.group_key)}
                        disabled={undo.isPending || entry.action === "remove"}
                        title={
                          entry.action === "remove"
                            ? strings.admin.duplicatesReal.undoUnavailable
                            : undefined
                        }
                        className="shrink-0 underline transition-colors hover:text-on-surface disabled:cursor-not-allowed disabled:no-underline disabled:opacity-50"
                      >
                        {strings.admin.duplicatesReal.undo}
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </details>
          )}
        </div>
      )}

      <Dialog
        open={resolveTarget !== null}
        onOpenChange={(open) => {
          if (!open) {
            setResolveTarget(null);
            setError(null);
          }
        }}
        title={strings.admin.duplicatesReal.resolveTitle}
        description={strings.admin.duplicatesReal.resolveBody}
      >
        <div className="flex flex-wrap justify-end gap-3">
          <Button
            variant="ghost"
            disabled={resolve.isPending}
            onClick={() => {
              setResolveTarget(null);
              setError(null);
            }}
          >
            {strings.common.cancel}
          </Button>
          <Button variant="outline" disabled={resolve.isPending} onClick={() => submit("acknowledge")}>
            {strings.admin.duplicatesReal.keepAll}
          </Button>
          <Button
            variant="destructive"
            disabled={resolve.isPending || targetSelected.size === 0}
            onClick={() => submit("remove")}
          >
            {strings.admin.duplicatesReal.removeSelected(targetSelected.size)}
          </Button>
        </div>
        {error && (
          <p role="alert" className="mt-3 text-sm text-error">
            {error}
          </p>
        )}
      </Dialog>
    </AdminPageLayout>
  );
}
