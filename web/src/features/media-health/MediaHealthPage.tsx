import { useState } from "react";
import { CircleCheck, RotateCw, Wand2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { useHealth } from "@/hooks/use-health";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import { usePendingEnrichmentPage, useEnqueueEnrichment } from "./hooks/use-pending-enrichment";
import {
  EMPTY_PENDING_FILTER,
  rowKey,
  toApiFilter,
  toTarget,
  type BulkEnrichmentRequest,
  type PendingFilter,
  type PendingRow,
} from "./lib/media-health";
import { AutoMatchConfirmDialog, type AutoMatchMode } from "./components/AutoMatchConfirmDialog";
import { ApplyJourneyDialog } from "./components/ApplyJourneyDialog";
import { BulkActionBar } from "./components/BulkActionBar";
import { EnrichmentStartedBanner } from "./components/EnrichmentStartedBanner";
import { PendingFilters } from "./components/PendingFilters";
import { PendingTable } from "./components/PendingTable";
import { PipelineStatus } from "./components/PipelineStatus";

/** The unified Media health surface: summary, filters, one pending table, and
 *  the bulk auto-match/apply flows. Missing-file cleanup intentionally lives
 *  outside this table. */
export function MediaHealthPage() {
  const health = useHealth();
  const [filter, setFilter] = useState<PendingFilter>(EMPTY_PENDING_FILTER);
  const [page, setPage] = useState(1);
  const [selected, setSelected] = useState<Map<string, PendingRow>>(() => new Map());
  const [autoMode, setAutoMode] = useState<AutoMatchMode | null>(null);
  const [autoError, setAutoError] = useState<string | null>(null);
  const [queueStarted, setQueueStarted] = useState(false);
  const [journeyTargets, setJourneyTargets] = useState<PendingRow[]>([]);
  const [journeyKey, setJourneyKey] = useState(0);

  const pending = usePendingEnrichmentPage(filter, page);
  const enqueue = useEnqueueEnrichment();

  const rows = pending.data?.rows ?? [];
  const total = pending.data?.total ?? 0;
  const pageSize = pending.data?.limit ?? 25;
  const totalPages = Math.max(1, Math.ceil(total / pageSize));
  const selectedCount = selected.size;
  const filterActive = filter.type !== "" || filter.libraryId !== "" || filter.bucket !== "";
  const refreshing = health.isFetching || pending.isFetching;

  function updateFilter(next: PendingFilter) {
    setFilter(next);
    setPage(1);
  }

  function toggleRow(row: PendingRow) {
    setSelected((current) => {
      const next = new Map(current);
      const key = rowKey(row);
      if (next.has(key)) {
        next.delete(key);
      } else {
        next.set(key, row);
      }
      return next;
    });
  }

  function togglePage(select: boolean) {
    setSelected((current) => {
      const next = new Map(current);
      for (const row of rows) {
        const key = rowKey(row);
        if (select) {
          next.set(key, row);
        } else {
          next.delete(key);
        }
      }
      return next;
    });
  }

  function clearSelection() {
    setSelected(new Map());
  }

  function openJourney(targets: readonly PendingRow[]) {
    setJourneyTargets([...targets]);
    setJourneyKey((key) => key + 1);
  }

  function confirmAutoMatch() {
    if (autoMode === null) return;
    setAutoError(null);
    const body: BulkEnrichmentRequest =
      autoMode === "all"
        ? { mode: "auto", filter: toApiFilter(filter) }
        : {
            mode: "auto",
            targets: Array.from(selected.values()).map(toTarget),
          };
    enqueue.mutate(body, {
      onSuccess: () => {
        setAutoMode(null);
        setQueueStarted(true);
        clearSelection();
      },
      onError: () => setAutoError(strings.admin.healthReal.autoMatch.failed),
    });
  }

  const autoCount = autoMode === "all" ? total : selectedCount;
  const libraries =
    health.data?.libraries.map((library) => ({
      id: library.library_id,
      name: library.name,
    })) ?? [];

  return (
    <AdminPageLayout
      title={strings.admin.healthReal.title}
      body={strings.settings.healthBody}
      actions={
        <Button
          variant="accent"
          onClick={() => {
            void health.refetch();
            void pending.refetch();
          }}
          disabled={refreshing}
        >
          {strings.admin.healthReal.runCheck}
        </Button>
      }
    >
      {health.isPending ? (
        <PageSkeleton shape="list" />
      ) : health.isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void health.refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : (
        <div className="space-y-6">
          {queueStarted && <EnrichmentStartedBanner onDismiss={() => setQueueStarted(false)} />}

          <div className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-xl border border-outline-variant/30 bg-surface-container p-4">
            <p className="flex items-center gap-2 font-medium text-on-surface">
              {health.data.summary === "ok" ? (
                <CircleCheck className="h-5 w-5 text-tertiary" aria-hidden="true" />
              ) : (
                <RotateCw className="h-5 w-5 text-error" aria-hidden="true" />
              )}
              {health.data.summary === "ok"
                ? strings.admin.healthReal.ok
                : strings.admin.healthReal.attention}
            </p>
            <p className="text-sm text-on-surface-variant">
              {strings.admin.healthReal.checkedAt} {formatRelativeTime(health.data.checked_at)}
            </p>
            {health.data.missing.count > 0 && (
              <p className="w-full text-sm text-on-surface-variant">
                {strings.admin.healthReal.missingNotListed(health.data.missing.count)}
              </p>
            )}
          </div>

          <section aria-label={strings.admin.healthReal.needsReview} className="space-y-3">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div>
                <h2 className="text-headline-md font-headline-md text-on-surface">
                  {strings.admin.healthReal.needsReview}
                </h2>
                <p className="mt-0.5 text-sm text-on-surface-variant">
                  {strings.admin.healthReal.needsReviewBody}
                </p>
              </div>
              <Button
                variant="outline"
                className="shrink-0 gap-1.5"
                disabled={enqueue.isPending || total === 0}
                onClick={() => {
                  setAutoError(null);
                  setAutoMode("all");
                }}
              >
                <Wand2 className="h-4 w-4" aria-hidden="true" />
                {strings.admin.healthReal.bulk.autoMatchAll}
              </Button>
            </div>

            <PendingFilters filter={filter} libraries={libraries} onChange={updateFilter} />

            <BulkActionBar
              selectedCount={selectedCount}
              busy={enqueue.isPending}
              onClear={clearSelection}
              onAutoMatchSelected={() => {
                setAutoError(null);
                setAutoMode("selected");
              }}
              onApplyMatches={() => openJourney(Array.from(selected.values()))}
            />

            {pending.isPending ? (
              <PageSkeleton shape="table" />
            ) : pending.isError ? (
              <ErrorState
                title={strings.error.generic}
                action={
                  <Button variant="outline" onClick={() => void pending.refetch()}>
                    {strings.error.retry}
                  </Button>
                }
              />
            ) : (
              <PendingTable
                rows={rows}
                selected={new Set(selected.keys())}
                onToggle={toggleRow}
                onTogglePage={togglePage}
                onFix={(row) => openJourney([row])}
                page={page}
                totalPages={totalPages}
                emptyLabel={
                  filterActive ? strings.admin.healthReal.emptyFiltered : undefined
                }
                onPrevious={() => setPage((value) => Math.max(1, value - 1))}
                onNext={() => setPage((value) => Math.min(totalPages, value + 1))}
              />
            )}
          </section>

          <PipelineStatus libraries={health.data.libraries} />

          <p className="text-xs text-on-surface-variant">{strings.admin.healthReal.note}</p>
        </div>
      )}

      <AutoMatchConfirmDialog
        mode={autoMode}
        count={autoCount}
        busy={enqueue.isPending}
        error={autoError}
        onClose={() => {
          if (!enqueue.isPending) {
            setAutoMode(null);
            setAutoError(null);
          }
        }}
        onConfirm={confirmAutoMatch}
      />

      {journeyTargets.length > 0 && (
        <ApplyJourneyDialog
          key={journeyKey}
          targets={journeyTargets}
          onClose={() => setJourneyTargets([])}
          onQueued={() => {
            setJourneyTargets([]);
            setQueueStarted(true);
            clearSelection();
          }}
        />
      )}
    </AdminPageLayout>
  );
}
