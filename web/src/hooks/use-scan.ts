import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";
import { client } from "@/lib/client";
import { browseKeys, homeKeys, libraryKeys } from "@/lib/query-keys";
import { useSseEvents } from "@/hooks/use-event-source";
import { INITIAL_SCAN_STATE, scanReducer, type ScanProgressState } from "@/hooks/scan-state";
import { loadScanProgress, saveScanProgress } from "@/hooks/scan-persistence";

/**
 * Live scan-pipeline hooks. The scan completes right after the filesystem walk
 * while enrichment and probe run as parallel background pools with their own
 * SSE events; trickplay is never fed by scans.
 */

export const SCAN_EVENT_NAMES = [
  "scan.started",
  "scan.walk_progress",
  "probe.batch_progress",
  "enrichment.progress",
  "scan.completed",
  "scan.cancelled",
] as const;

/** Live in-memory scan progress for one library, `undefined` until the first
 *  event; the API stays the source of truth, so a missed final event is healed
 *  by the invalidation below. */
export function useScanProgress(libraryId: string): ScanProgressState | undefined {
  const queryClient = useQueryClient();
  const [state, setState] = useState<typeof INITIAL_SCAN_STATE | undefined>(undefined);

  useSseEvents(SCAN_EVENT_NAMES, (payload) => {
    if (payload.library_id !== libraryId) return;
    setState((prev) => scanReducer(prev ?? INITIAL_SCAN_STATE, payload));

    // On a final pool event or `scan.completed`, flip the card from the API
    // rather than the ticker: `run_complete` is precise, done>=total covers
    // probes whose last tick predates that marker.
    const finalPoolEvent =
      (payload.event === "enrichment.progress" ||
        payload.event === "probe.batch_progress") &&
      (payload.run_complete === true ||
        (typeof payload.done === "number" &&
          typeof payload.total === "number" &&
          payload.done >= payload.total));
    if (
      finalPoolEvent ||
      payload.event === "scan.completed" ||
      payload.event === "scan.cancelled"
    ) {
      // One `all` invalidation also covers `libraryKeys.detail` (a prefix).
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
      // The library grid is a browse query; without this it keeps pre-scan state.
      void queryClient.invalidateQueries({
        queryKey: browseKeys.scope("library", libraryId),
      });
    }
  }, () => {
    // On reconnect, re-read the persisted library snapshot to heal missed events.
    void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
    void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
    void queryClient.invalidateQueries({ queryKey: browseKeys.scope("library", libraryId) });
  });

  return state;
}

/** SSE progress can arrive many times per second, so persistence is throttled
 *  to one write per window (leading write + trailing flush). */
const PERSIST_THROTTLE_MS = 2_000;

/**
 * Scan progress across several libraries for the wizard: seeds from
 * localStorage on mount and persists updates so a mid-scan refresh survives.
 */
export function useScansProgress(
  libraryIds: readonly string[],
): Partial<Record<string, ScanProgressState>> {
  const queryClient = useQueryClient();
  const [state, setState] = useState<Record<string, ScanProgressState>>(() => {
    const seed: Record<string, ScanProgressState> = {};
    for (const id of libraryIds) {
      const saved = loadScanProgress(id);
      if (saved) seed[id] = saved;
    }
    return seed;
  });
  // Mirror of `state`, written only by the SSE handler, so the next state is
  // computed outside the `setState` updater and persistence never runs in one.
  const stateRef = useRef(state);

  // Events stage the newest state per library here; the flush writes at most
  // once per window. The trailing timer and unmount flush keep the latest state.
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
      // Leading edge: nothing written in this window yet.
      flushPending();
      return;
    }
    flushTimer.current = window.setTimeout(flushPending, delay);
  }, [flushPending]);

  // Unmount (refresh, step change): flush the staged window so the next mount seeds it.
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
    if (payload.event === "scan.completed" || payload.event === "scan.cancelled") {
      // One `all` invalidation also covers `libraryKeys.detail` (a prefix).
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
      // The grid for this library is a browse query of its own.
      void queryClient.invalidateQueries({
        queryKey: browseKeys.scope("library", libraryId),
      });
    }
    // A terminal enrichment tick lands the run's final counters: heal stale
    // library status so a show-first run flips to done despite 0/0 items.
    if (payload.event === "enrichment.progress" && payload.run_complete === true) {
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
      void queryClient.invalidateQueries({
        queryKey: browseKeys.scope("library", libraryId),
      });
    }
  }, () => {
    // Reconnect: the persisted status is authoritative, so re-read it and the grids.
    void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
    void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
    for (const id of libraryIds) {
      void queryClient.invalidateQueries({ queryKey: browseKeys.scope("library", id) });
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
