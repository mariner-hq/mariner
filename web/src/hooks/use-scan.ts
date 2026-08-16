import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";
import { client } from "@/lib/client";
import { homeKeys, libraryKeys } from "@/lib/query-keys";
import { useSseEvents, type SsePayload } from "@/hooks/use-event-source";

/**
 * Live scan-pipeline state for one library (MAR-101).
 *
 * With the async pool architecture the scan completes immediately after the
 * filesystem walk. Enrichment (metadata), probing (ffprobe), and trickplay
 * (sprite generation) run as independent background pools and publish their
 * own SSE events — the scan is already "complete" while those still run.
 *
 * Events: `scan.started` → `scan.walk_progress` → `scan.completed` (seconds),
 * then `enrichment.progress` / `probe.batch_progress` / `trickplay.batch_progress`
 * in parallel (minutes to hours).
 */

/** Event names the scan pipeline and background pools emit. */
export const SCAN_EVENT_NAMES = [
  "scan.started",
  "scan.walk_progress",
  "probe.batch_progress",
  "enrichment.progress",
  "scan.completed",
  "trickplay.batch_progress",
  "trickplay.generated",
] as const;

/** The scan's lifecycle: walk is the only blocking phase. */
export type ScanPhase = "idle" | "walk" | "complete";

export interface ScanProgressState {
  phase: ScanPhase;
  /** Files found so far (walk phase). */
  filesFound?: number;
  /** Probe (ffprobe) counters — arrive after scan.completed. */
  probeDone?: number;
  probeTotal?: number;
  probeFailed?: number;
  /** Enrichment (metadata) counters — arrive after scan.completed. */
  enrichDone?: number;
  enrichTotal?: number;
  enrichFailed?: number;
  /** Wall-clock pipeline duration in seconds (complete phase). */
  durationSecs?: number;
  /** Files that couldn't be read during the walk. */
  issues?: number;
  /** Items that failed enrichment. */
  enrichmentFailures?: number;
  /** Filesystem paths of items that failed enrichment. */
  enrichmentFailedPaths?: string[];
  /** Files inserted by the walk — the "N items added" summary. */
  itemsAdded?: number;
  /** Items successfully enriched with metadata. */
  itemsEnriched?: number;
  /** Items enqueued for background trickplay generation (scan.completed). */
  trickplayQueued?: number;
  /** Trickplay items done so far (generated + already_fresh). */
  trickplayDone?: number;
  /** Trickplay items total (from batch_progress). */
  trickplayTotal?: number;
  /** Trickplay items that failed generation. */
  trickplayFailed?: number;
}

export const INITIAL_SCAN_STATE: ScanProgressState = { phase: "idle" };

const LS_KEY_PREFIX = "mariner:scan:";

/** Runtime guard for localStorage payloads (ADR-057): localStorage is a trust
 *  boundary — `JSON.parse` yields any shape, and a valid-JSON-wrong-shape
 *  payload must not flow into scan state. `phase` is the required
 *  discriminator; the optional counters are type-normalized downstream
 *  (`num()`, `??` defaults), mirroring this file's defensive accessor style. */
export function isScanProgressState(value: unknown): value is ScanProgressState {
  if (typeof value !== "object" || value === null) return false;
  const candidate = value as Record<string, unknown>;
  return candidate.phase === "idle" || candidate.phase === "walk" || candidate.phase === "complete";
}

/** @internal — exported for tests. */
export function loadScanProgress(libraryId: string): ScanProgressState | undefined {
  try {
    const raw = localStorage.getItem(LS_KEY_PREFIX + libraryId);
    if (raw) {
      const parsed: unknown = JSON.parse(raw);
      if (isScanProgressState(parsed)) return parsed;
    }
  } catch { /* corrupted — treat as missing */ }
  return undefined;
}

export function saveScanProgress(libraryId: string, state: ScanProgressState): void {
  try {
    localStorage.setItem(LS_KEY_PREFIX + libraryId, JSON.stringify(state));
  } catch { /* quota exceeded — silently drop */ }
}

function num(value: unknown): number | undefined {
  return typeof value === "number" ? value : undefined;
}

/** Whether any background pools are still processing items for this library. */
export function isBackgroundProcessing(state: { enrichDone?: number; enrichTotal?: number; probeDone?: number; probeTotal?: number; trickplayDone?: number; trickplayTotal?: number; trickplayQueued?: number; phase?: unknown }): boolean {
  const enrichActive =
    (state.enrichTotal ?? 0) > 0 && (state.enrichDone ?? 0) < (state.enrichTotal ?? 0);
  const probeActive =
    (state.probeTotal ?? 0) > 0 && (state.probeDone ?? 0) < (state.probeTotal ?? 0);
  const trickplayQueued = state.trickplayQueued ?? 0;
  const trickplayTotal = Math.max(state.trickplayTotal ?? 0, trickplayQueued);
  const trickplayActive =
    trickplayTotal > 0 && (state.trickplayDone ?? 0) < trickplayTotal;
  return enrichActive || probeActive || trickplayActive;
}

/** Reduce one SSE payload into the scan progress state (exported for tests). */
export function scanReducer(state: ScanProgressState, payload: SsePayload): ScanProgressState {
  switch (payload.event) {
    case "scan.started":
      // Reset per-scan pool counters so a new scan starts from zero.
      return {
        ...INITIAL_SCAN_STATE,
        phase: "walk",
      };
    case "scan.walk_progress":
      return { ...state, phase: "walk", filesFound: num(payload.files_found) };
    case "scan.completed": {
      const scan = payload.scan as { issues?: unknown[]; files_inserted?: number } | undefined;
      return {
        ...state,
        phase: "complete",
        durationSecs: num(payload.duration_secs),
        issues: scan?.issues?.length,
        itemsAdded: num(scan?.files_inserted),
        trickplayQueued: num(payload.trickplay_enqueued),
      };
    }
    case "probe.batch_progress":
      return {
        ...state,
        probeDone: num(payload.done),
        probeTotal: num(payload.total),
        probeFailed: num(payload.failed),
      };
    case "enrichment.progress":
      return {
        ...state,
        enrichDone: num(payload.done),
        enrichTotal: num(payload.total),
        enrichFailed: num(payload.failed),
        enrichmentFailedPaths: Array.isArray(payload.failed_paths)
          ? (payload.failed_paths as string[])
          : undefined,
      };
    case "trickplay.batch_progress":
      return {
        ...state,
        trickplayDone: num(payload.done),
        // Blend the live batch_progress total with any prior anchors so
        // the counter never regresses. trickplayQueued is included
        // defensively — in the current async-pool architecture the
        // orchestrator sets it to 0 (probe feeds trickplay), but the
        // field still exists in the scan.completed event.
        trickplayTotal: Math.max(
          state.trickplayTotal ?? 0,
          state.trickplayQueued ?? 0,
          num(payload.total) ?? 0,
        ),
        trickplayFailed: num(payload.failed),
      };
    case "trickplay.generated": {
      const current = state.trickplayDone ?? 0;
      const ceiling = Math.max(
        state.trickplayTotal ?? 0,
        state.trickplayQueued ?? 0,
      );
      return {
        ...state,
        trickplayDone: Math.min(current + 1, ceiling || current + 1),
      };
    }
    default:
      return state;
  }
}

/** Live scan progress for one library; `undefined` until the first event.
 *
 * Pure in-memory SSE ticker — the API is the source of truth for the admin
 * cards (phase + terminal counters come from `library.enrichment_status` /
 * `library.probe_status` on mount and on every refetch/invalidation).
 * localStorage is gone from this path (Step 9): a stale snapshot can no
 * longer freeze a card, and a missed final event is healed by the final-event
 * invalidation below. The wizard keeps its own localStorage-backed hook
 * ([`useScansProgress`]). */
export function useScanProgress(libraryId: string): ScanProgressState | undefined {
  const queryClient = useQueryClient();
  const [state, setState] = useState<ScanProgressState | undefined>(undefined);

  useSseEvents(SCAN_EVENT_NAMES, (payload) => {
    if (payload.library_id !== libraryId) return;
    setState((prev) => scanReducer(prev ?? INITIAL_SCAN_STATE, payload));

    // Reconverge with the server: a final enrichment/probe event means the
    // server has (or is about to write) status='done' with the terminal
    // counters — the card must flip from the API, never from the ticker.
    // scan.completed does the same for last_scan_at / walk completion.
    const finalPoolEvent =
      (payload.event === "enrichment.progress" ||
        payload.event === "probe.batch_progress") &&
      typeof payload.done === "number" &&
      typeof payload.total === "number" &&
      payload.done >= payload.total;
    if (finalPoolEvent || payload.event === "scan.completed") {
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.detail(libraryId) });
    }
  });

  return state;
}

/** Aggregate phase: complete only when every library is complete and no
 *  background pools are still processing. */
export type AggregateScanPhase = ScanPhase | "finishing";

export interface AggregateScanProgress extends Omit<ScanProgressState, "phase"> {
  phase: AggregateScanPhase;
}

function sumValues(
  states: readonly ScanProgressState[],
  pick: (state: ScanProgressState) => number | undefined,
): number | undefined {
  const values = states.map(pick).filter((value): value is number => value !== undefined);
  return values.length > 0 ? values.reduce((a, b) => a + b, 0) : undefined;
}

export function aggregateScanProgress(states: readonly ScanProgressState[]): AggregateScanProgress {
  if (states.length === 0) return { ...INITIAL_SCAN_STATE };
  const allComplete = states.every((state) => state.phase === "complete");
  const anyWalking = states.some((state) => state.phase === "walk");
  const anyProcessing = states.some((state) => isBackgroundProcessing(state));
  const phase: AggregateScanPhase = allComplete && !anyProcessing
    ? "complete"
    : anyWalking
      ? "walk"
      : allComplete
        ? "finishing"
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
    itemsEnriched: sumValues(states, (state) => state.itemsEnriched),
    issues: sumValues(states, (state) => state.issues),
    enrichmentFailures: sumValues(states, (state) => state.enrichmentFailures),
    trickplayQueued: sumValues(states, (state) => state.trickplayQueued),
    trickplayDone: sumValues(states, (state) => state.trickplayDone),
    trickplayTotal: sumValues(states, (state) => state.trickplayTotal),
    trickplayFailed: sumValues(states, (state) => state.trickplayFailed),
    enrichmentFailedPaths: (() => {
      const paths = states.flatMap((state) => state.enrichmentFailedPaths ?? []);
      return paths.length > 0 ? paths : undefined;
    })(),
  };
}

/** Throttle window for the wizard's localStorage persistence — SSE progress
 *  events can arrive many times per second; each one used to run a
 *  synchronous stringify + `setItem`. At most one write per window, with a
 *  leading write and a trailing flush so the latest state always lands. */
const PERSIST_THROTTLE_MS = 2_000;

/**
 * Scan progress across several libraries at once (wizard step 3).
 * Seeds from localStorage on mount and persists every SSE update itself,
 * so the wizard survives a refresh mid-scan.
 */
export function useScansProgress(
  libraryIds: readonly string[],
): Partial<Record<string, ScanProgressState>> {
  const queryClient = useQueryClient();
  // Seed from localStorage on mount (survives refresh).
  const [state, setState] = useState<Record<string, ScanProgressState>>(() => {
    const seed: Record<string, ScanProgressState> = {};
    for (const id of libraryIds) {
      const saved = loadScanProgress(id);
      if (saved) seed[id] = saved;
    }
    return seed;
  });
  // Mirror of `state` kept in sync by the SSE handler — the handler's only
  // writer. The next state is computed from it outside the `setState`
  // updater, so persistence never runs inside a React updater.
  const stateRef = useRef(state);

  // Throttled persistence: events stage the newest state per library here;
  // the flush writes at most once per window. The trailing timer and the
  // unmount flush guarantee the latest state survives a refresh mid-scan
  // even if the stream goes quiet (or the tab closes) inside a window.
  const pendingWrites = useRef(new Map<string, ScanProgressState>());
  const lastFlushAt = useRef(0);
  const flushTimer = useRef<number | null>(null);

  const flushPending = useCallback(() => {
    flushTimer.current = null;
    if (pendingWrites.current.size === 0) return;
    for (const [libraryId, next] of pendingWrites.current) {
      saveScanProgress(libraryId, next);
    }
    pendingWrites.current.clear();
    lastFlushAt.current = Date.now();
  }, []);

  const scheduleFlush = useCallback(() => {
    if (flushTimer.current !== null) return;
    const delay = Math.max(0, PERSIST_THROTTLE_MS - (Date.now() - lastFlushAt.current));
    if (delay === 0) {
      // Leading edge: nothing written in this window yet — persist now.
      flushPending();
      return;
    }
    flushTimer.current = window.setTimeout(flushPending, delay);
  }, [flushPending]);

  // Unmount (refresh, wizard step change): clear the pending timer and write
  // the staged window now, so the next mount seeds the latest state.
  useEffect(() => {
    return () => {
      if (flushTimer.current !== null) window.clearTimeout(flushTimer.current);
      flushPending();
    };
  }, [flushPending]);

  useSseEvents(SCAN_EVENT_NAMES, (payload) => {
    const libraryId = payload.library_id;
    if (typeof libraryId !== "string" || !libraryIds.includes(libraryId)) return;
    const current = stateRef.current[libraryId] ?? INITIAL_SCAN_STATE;
    const next = scanReducer(current, payload);
    stateRef.current = { ...stateRef.current, [libraryId]: next };
    setState(stateRef.current);
    pendingWrites.current.set(libraryId, next);
    scheduleFlush();
    if (payload.event === "scan.completed") {
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.detail(libraryId) });
      void queryClient.invalidateQueries({ queryKey: homeKeys.latestAdditions });
    }
  });

  return state;
}

/** Start a scan pipeline for a library (admin only). */
export function useStartScan() {
  return useMutation<void, unknown, string>({
    mutationFn: async (id) => {
      await client.libraries.scan.post(id);
    },
    onSuccess: (_data, id) => {
      saveScanProgress(id, { phase: "walk", filesFound: 0 });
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
