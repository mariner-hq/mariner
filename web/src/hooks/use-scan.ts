import { useMutation, useQueryClient } from "@tanstack/react-query";
import { client } from "@/lib/client";
import { homeKeys, libraryKeys } from "@/lib/query-keys";
import { useQueryCacheData } from "@/hooks/use-query-cache";
import { useSseEvents, type SsePayload } from "@/hooks/use-event-source";

/**
 * Live scan-pipeline state for one library (MAR-101).
 *
 * The server streams `scan.started` → `scan.walk_progress` →
 * `probe.batch_progress` → `enrichment.progress` → `scan.completed` over the
 * single SSE connection; this hook reduces those events into one state object
 * per library, stored in the query cache (read via `useQueryCacheData` because
 * the observer doesn't re-render on direct cache writes in this stack).
 */

/** Event names the scan pipeline can emit (MAR-101 + existing MAR-024 events). */
export const SCAN_EVENT_NAMES = [
  "scan.started",
  "scan.walk_progress",
  "probe.batch_progress",
  "enrichment.progress",
  "scan.completed",
] as const;

export type ScanPhase = "idle" | "walk" | "probe" | "enrich" | "complete";

export interface ScanProgressState {
  phase: ScanPhase;
  /** Files found so far (walk phase). */
  filesFound?: number;
  probeDone?: number;
  probeTotal?: number;
  /** Items enriched so far / total (enrichment phase). */
  enrichDone?: number;
  enrichTotal?: number;
  enrichFailed?: number;
  /** Wall-clock pipeline duration in seconds (complete phase). */
  durationSecs?: number;
  /** Files that couldn't be read during the walk (complete phase). */
  issues?: number;
  /** Items that failed enrichment (complete phase). */
  enrichmentFailures?: number;
  /** Files inserted by the walk — the "N items added" summary (complete phase). */
  itemsAdded?: number;
}

export const INITIAL_SCAN_STATE: ScanProgressState = { phase: "idle" };

function num(value: unknown): number | undefined {
  return typeof value === "number" ? value : undefined;
}

/** Reduce one SSE payload into the scan progress state (exported for tests). */
export function scanReducer(state: ScanProgressState, payload: SsePayload): ScanProgressState {
  switch (payload.event) {
    case "scan.started":
      return { ...state, phase: "walk" };
    case "scan.walk_progress":
      return { ...state, phase: "walk", filesFound: num(payload.files_found) };
    case "probe.batch_progress":
      return {
        ...state,
        phase: "probe",
        probeDone: num(payload.done),
        probeTotal: num(payload.total),
      };
    case "enrichment.progress":
      return {
        ...state,
        phase: "enrich",
        enrichDone: num(payload.done),
        enrichTotal: num(payload.total),
        enrichFailed: num(payload.failed),
      };
    case "scan.completed": {
      const scan = payload.scan as { issues?: unknown[]; files_inserted?: number } | undefined;
      const enrichment = payload.enrichment as { items_failed?: number } | undefined;
      const issues = scan?.issues?.length;
      return {
        ...state,
        phase: "complete",
        durationSecs: num(payload.duration_secs),
        issues,
        enrichmentFailures: enrichment?.items_failed,
        itemsAdded: num(scan?.files_inserted),
      };
    }
    default:
      return state;
  }
}

/** Live scan progress for one library; `undefined` until the first event. */
export function useScanProgress(libraryId: string): ScanProgressState | undefined {
  const queryClient = useQueryClient();

  useSseEvents(SCAN_EVENT_NAMES, (payload) => {
    if (payload.library_id !== libraryId) return;
    queryClient.setQueryData<ScanProgressState>(
      libraryKeys.scanProgress(libraryId),
      (current) => scanReducer(current ?? INITIAL_SCAN_STATE, payload),
    );
    if (payload.event === "scan.completed") {
      // Item counts / last_scan_at changed — refresh the library surfaces.
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.detail(libraryId) });
      void queryClient.invalidateQueries({ queryKey: homeKeys.latestAdditions });
    }
  });

  return useQueryCacheData<ScanProgressState>(libraryKeys.scanProgress(libraryId));
}

/** The aggregate phase widens the pipeline phases with a UI-only state: a mix
 *  of complete and still-running libraries reads as "Almost done". */
export type AggregateScanPhase = ScanPhase | "finishing";

/** One state across several concurrently-scanned libraries (wizard step 3,
 *  admin list): complete only when every library is complete; counters summed. */
export interface AggregateScanProgress extends Omit<ScanProgressState, "phase"> {
  phase: AggregateScanPhase;
}

const PHASE_RANK: Record<ScanPhase, number> = {
  idle: 0,
  walk: 1,
  probe: 2,
  enrich: 3,
  complete: 4,
};

function sumValues(
  states: readonly ScanProgressState[],
  pick: (state: ScanProgressState) => number | undefined,
): number | undefined {
  const values = states.map(pick).filter((value): value is number => value !== undefined);
  return values.length > 0 ? values.reduce((a, b) => a + b, 0) : undefined;
}

/** Aggregate per-library progress states into one wizard-style state (exported
 *  for tests). Complete only when every library is complete; complete-plus-
 *  running renders as `finishing` ("Almost done"); otherwise the furthest
 *  pipeline phase wins. */
export function aggregateScanProgress(states: readonly ScanProgressState[]): AggregateScanProgress {
  if (states.length === 0) return { ...INITIAL_SCAN_STATE };
  const maxRank = states.reduce((max, state) => Math.max(max, PHASE_RANK[state.phase]), 0);
  const allComplete = states.every((state) => state.phase === "complete");
  const someComplete = states.some((state) => state.phase === "complete");
  const phase: AggregateScanPhase = allComplete
    ? "complete"
    : someComplete
      ? "finishing"
      : maxRank >= 3
        ? "enrich"
        : maxRank >= 2
          ? "probe"
          : maxRank >= 1
            ? "walk"
            : "idle";
  return {
    phase,
    filesFound: sumValues(states, (state) => state.filesFound),
    probeDone: sumValues(states, (state) => state.probeDone),
    probeTotal: sumValues(states, (state) => state.probeTotal),
    enrichDone: sumValues(states, (state) => state.enrichDone),
    enrichTotal: sumValues(states, (state) => state.enrichTotal),
    enrichFailed: sumValues(states, (state) => state.enrichFailed),
    itemsAdded: sumValues(states, (state) => state.itemsAdded),
    issues: sumValues(states, (state) => state.issues),
    enrichmentFailures: sumValues(states, (state) => state.enrichmentFailures),
  };
}

/** Whether the measured phases (probe/enrich) are done but the pipeline hasn't
 *  emitted `scan.completed` — the remaining work (e.g. trickplay sprite
 *  generation, MAR-044) publishes no progress events, so the UI must not claim
 *  100% while it is still running.
 */
export function isScanMeasurementComplete(state: {
  phase: string;
  probeDone?: number;
  probeTotal?: number;
  enrichDone?: number;
  enrichTotal?: number;
}): boolean {
  if (state.phase === "probe") {
    return (state.probeTotal ?? 0) > 0 && (state.probeDone ?? 0) >= (state.probeTotal ?? 0);
  }
  if (state.phase === "enrich") {
    return (state.enrichTotal ?? 0) > 0 && (state.enrichDone ?? 0) >= (state.enrichTotal ?? 0);
  }
  return false;
}

/**
 * Scan progress across several libraries at once (wizard step 3, admin list):
 * one SSE subscription and one cache entry (`Record<libraryId, state>`), each
 * library reduced with the same `scanReducer` as the single-library hook — and
 * mirrored into the per-library keys so single-library consumers (admin scan
 * cards) stay in sync. The handler closes over the current `libraryIds` via
 * the `useSseEvents` ref, so a growing id list is always current.
 */
export function useScansProgress(
  libraryIds: readonly string[],
): Partial<Record<string, ScanProgressState>> {
  const queryClient = useQueryClient();

  useSseEvents(SCAN_EVENT_NAMES, (payload) => {
    const libraryId = payload.library_id;
    if (typeof libraryId !== "string" || !libraryIds.includes(libraryId)) return;
    queryClient.setQueryData<ScanProgressState>(libraryKeys.scanProgress(libraryId), (current) =>
      scanReducer(current ?? INITIAL_SCAN_STATE, payload),
    );
    queryClient.setQueryData<Record<string, ScanProgressState>>(libraryKeys.scansProgress, (current) => {
      const previous = current?.[libraryId] ?? INITIAL_SCAN_STATE;
      return { ...(current ?? {}), [libraryId]: scanReducer(previous, payload) };
    });
    // Each SSE event writes to both the per-library key (so single-library
    // consumers like the admin card stay in sync with a wizard-driven scan)
    // and the aggregate key (so the wizard's single bar sums correctly). The
    // event rate is a few per second — well within React's batching budget.
    if (payload.event === "scan.completed") {
      // Item counts / last_scan_at changed — refresh the library surfaces.
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.detail(libraryId) });
      void queryClient.invalidateQueries({ queryKey: homeKeys.latestAdditions });
    }
  });

  return useQueryCacheData<Record<string, ScanProgressState>>(libraryKeys.scansProgress) ?? {};
}

/** Start a scan pipeline for a library (admin only). */
export function useStartScan() {
  const queryClient = useQueryClient();
  return useMutation<void, unknown, string>({
    mutationFn: async (id) => {
      await client.libraries.scan.post(id);
    },
    onSuccess: (_data, id) => {
      // Optimistically show the walk phase; SSE events refine it.
      queryClient.setQueryData<ScanProgressState>(libraryKeys.scanProgress(id), {
        phase: "walk",
        filesFound: 0,
      });
    },
  });
}

/** Request cancellation of a running scan (cooperative). */
export function useCancelScan() {
  return useMutation<void, unknown, string>({
    mutationFn: async (id) => {
      await client.libraries.scan.cancel.post(id);
    },
  });
}
