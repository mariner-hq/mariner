import { useState } from "react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { ToggleChip } from "@/components/browse/FilterPopover";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { useHealth, useRemoveHealthItem } from "@/hooks/use-health";
import { strings } from "@/lib/strings";
import { usePendingEnrichmentPage, useEnqueueEnrichment } from "./hooks/use-pending-enrichment";
import {
  EMPTY_PENDING_FILTER,
  rowKey,
  toTarget,
  type BulkEnrichmentRequest,
  type PendingFilter,
  type PendingRow,
} from "./lib/media-health";
import { AutoMatchConfirmDialog } from "./components/AutoMatchConfirmDialog";
import { ApplyJourneyDialog } from "./components/ApplyJourneyDialog";
import { BulkActionBar } from "./components/BulkActionBar";
import { EnrichmentStartedBanner } from "./components/EnrichmentStartedBanner";
import { HealthStatusControl } from "./components/HealthStatusControl";
import { MediaHealthFilters } from "./components/MediaHealthFilters";
import { CollisionsSection } from "./components/CollisionsSection";
import { EpisodeGapsSection } from "./components/EpisodeGapsSection";
import { MissingFilesSection } from "./components/MissingFilesSection";
import { PendingTable } from "./components/PendingTable";
import { useRematchShow } from "./hooks/use-rematch-show";

function groupCount(group: unknown): number {
  if (typeof group !== "object" || group === null || !("count" in group)) return 0;
  return typeof group.count === "number" ? group.count : 0;
}

/** Defensive read of the health response's unmatched subgroup totals. */
function unmatchedTotal(value: unknown): number {
  if (typeof value !== "object" || value === null) return 0;
  const items = "items" in value ? value.items : undefined;
  const shows = "shows" in value ? value.shows : undefined;
  return groupCount(items) + groupCount(shows);
}

/** The unified Media health surface: summary, filters, one pending table, and
 *  the bulk auto-match/apply flows. Missing-file cleanup intentionally lives
 *  outside this table. */
export function MediaHealthPage() {
  const health = useHealth();
  const [filter, setFilter] = useState<PendingFilter>(EMPTY_PENDING_FILTER);
  const [page, setPage] = useState(1);
  const [selected, setSelected] = useState<Map<string, PendingRow>>(() => new Map());
  const [autoConfirm, setAutoConfirm] = useState(false);
  const [autoError, setAutoError] = useState<string | null>(null);
  const [queueStarted, setQueueStarted] = useState(false);
  const [journeyTargets, setJourneyTargets] = useState<PendingRow[]>([]);
  const [journeyKey, setJourneyKey] = useState(0);

  const pending = usePendingEnrichmentPage(filter, page);
  const enqueue = useEnqueueEnrichment();
  const removeMissing = useRemoveHealthItem();
  const rematch = useRematchShow();
  const [actionError, setActionError] = useState<string | null>(null);
  const [rematchError, setRematchError] = useState<string | null>(null);
  const [rematchNotice, setRematchNotice] = useState<string | null>(null);
  const [rematchShowId, setRematchShowId] = useState<string | undefined>(undefined);

  const rows = pending.data?.rows ?? [];
  const unmatchedCount = unmatchedTotal(health.data?.unmatched);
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
    setAutoError(null);
    const body: BulkEnrichmentRequest = {
      mode: "auto",
      targets: Array.from(selected.values()).map(toTarget),
    };
    enqueue.mutate(body, {
      onSuccess: () => {
        setAutoConfirm(false);
        setQueueStarted(true);
        clearSelection();
      },
      onError: () => setAutoError(strings.admin.healthReal.autoMatch.failed),
    });
  }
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
        health.data ? (
          <HealthStatusControl
            summary={health.data.summary}
            checkedAt={health.data.checked_at}
            refreshing={refreshing}
            onRefresh={() => {
              void health.refetch();
              void pending.refetch();
            }}
          />
        ) : (
          <Button
            variant="outline"
            onClick={() => {
              void health.refetch();
              void pending.refetch();
            }}
            disabled={refreshing}
          >
            {strings.admin.healthReal.runCheck}
          </Button>
        )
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
              <MediaHealthFilters
                filter={filter}
                libraries={libraries}
                onChange={updateFilter}
              />
            </div>

            {unmatchedCount > 0 && (
              <ToggleChip
                active={filter.bucket === "unmatched"}
                onClick={() => updateFilter({
                  ...filter,
                  bucket: filter.bucket === "unmatched" ? "" : "unmatched",
                })}
              >
                {strings.admin.healthReal.unmatchedCount(unmatchedCount)}
              </ToggleChip>
            )}

            <BulkActionBar
              selectedCount={selectedCount}
              busy={enqueue.isPending}
              onClear={clearSelection}
              onAutoMatchSelected={() => {
                setAutoError(null);
                setAutoConfirm(true);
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

          <CollisionsSection
            items={health.data.collisions.items}
            count={health.data.collisions.count}
            truncated={health.data.collisions.truncated}
          />

          <EpisodeGapsSection
            shows={health.data.episode_gaps.shows}
            count={health.data.episode_gaps.count}
            truncated={health.data.episode_gaps.truncated}
            busyShowId={rematchShowId}
            error={rematchError}
            notice={rematchNotice}
            onRematch={(showId) => {
              setRematchError(null);
              setRematchNotice(null);
              setRematchShowId(showId);
              rematch.mutate(showId, {
                onSuccess: () => setRematchNotice(strings.admin.healthReal.gapRematchStarted),
                onError: () => setRematchError(strings.admin.healthReal.gapRematchFailed),
                onSettled: () => setRematchShowId(undefined),
              });
            }}
          />

          <MissingFilesSection
            items={health.data.missing.items}
            count={health.data.missing.count}
            busy={removeMissing.isPending}
            error={actionError}
            onRemove={(id) =>
              removeMissing.mutate(id, {
                onError: () =>
                  setActionError(strings.common.unknownError),
              })
            }
          />
        </div>
      )}

      <AutoMatchConfirmDialog
        open={autoConfirm}
        count={selectedCount}
        busy={enqueue.isPending}
        error={autoError}
        onClose={() => {
          if (!enqueue.isPending) {
            setAutoConfirm(false);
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
