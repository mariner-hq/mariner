import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";
import { client } from "@/lib/client";
import { browseKeys, homeKeys, libraryKeys } from "@/lib/query-keys";
import { useSseEvents } from "@/hooks/use-event-source";
import { INITIAL_SCAN_STATE, scanReducer, type ScanProgressState } from "@/hooks/scan-state";
import { loadScanProgress, saveScanProgress } from "@/hooks/scan-persistence";

/**
 * Live scan-pipeline hooks.
 *
 * With the async pool architecture the scan completes immediately after the
 * filesystem walk. Enrichment (metadata) and probing (ffprobe) run as
 * independent background pools and publish their own SSE events — the scan
 * is already "complete" while those still run. Trickplay generation is
 * deliberately NOT part of this pipeline (user decision 2026-08-30): it is
 * fed on-demand and by the manual admin pass, never by scans.
 *
 * Events: `scan.started` → `scan.walk_progress` → `scan.completed` (seconds),
 * then `enrichment.progress` / `probe.batch_progress` in parallel (minutes
 * to hours).
 *
 * The pure state machinery (reducer, aggregation, persistence) lives in
 * `scan-state.ts` / `scan-persistence.ts`; this module only owns the hooks.
 */

/** Event names the scan pipeline and background pools emit. */
export const SCAN_EVENT_NAMES = [
  "scan.started",
  "scan.walk_progress",
  "probe.batch_progress",
  "enrichment.progress",
  "scan.completed",
] as const;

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
  const [state, setState] = useState<typeof INITIAL_SCAN_STATE | undefined>(undefined);

  useSseEvents(SCAN_EVENT_NAMES, (payload) => {
    if (payload.library_id !== libraryId) return;
    setState((prev) => scanReducer(prev ?? INITIAL_SCAN_STATE, payload));

    // Reconverge with the server: a final enrichment/probe event means the
    // server has (or is about to write) status='done' with the terminal
    // counters — the card must flip from the API, never from the ticker.
    // scan.completed does the same for last_scan_at / walk completion.
    // `run_complete` is the precise terminal marker; the done>=total fallback
    // covers probe (and item runs whose final tick predates the marker).
    const finalPoolEvent =
      (payload.event === "enrichment.progress" ||
        payload.event === "probe.batch_progress") &&
      (payload.run_complete === true ||
        (typeof payload.done === "number" &&
          typeof payload.total === "number" &&
          payload.done >= payload.total));
    if (finalPoolEvent || payload.event === "scan.completed") {
      // `libraryKeys.detail` is a prefix of `libraryKeys.all`, so the single
      // `all` invalidation reaches every library-scoped query — a separate
      // detail invalidation here would double-fire for nothing (N12).
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      // The library grid reads a browse query: without this a finished scan
      // leaves the grid showing the pre-scan state.
      void queryClient.invalidateQueries({
        queryKey: browseKeys.scope("library", libraryId),
      });
    }
  }, () => {
    // A reconnect is a recovery point: events missed while the stream was
    // down are healed by re-reading the persisted library snapshot.
    void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
    void queryClient.invalidateQueries({ queryKey: browseKeys.scope("library", libraryId) });
  });

  return state;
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
      // `libraryKeys.all` covers `libraryKeys.detail` (prefix) — one
      // invalidation, not two (N12).
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
      // The grid for this library is a browse query of its own.
      void queryClient.invalidateQueries({
        queryKey: browseKeys.scope("library", libraryId),
      });
    }
    // A terminal enrichment tick (run_complete) means the run's final
    // counters just landed — heal any stale library status the same way the
    // admin card does, so a TV (show-first) run can flip to done without
    // relying on the item counters (which stay 0/0).
    if (payload.event === "enrichment.progress" && payload.run_complete === true) {
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({
        queryKey: browseKeys.scope("library", libraryId),
      });
    }
  }, () => {
    // Reconnect recovery: re-read every library snapshot and the grids the
    // wizard may be showing. The persisted status is authoritative.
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
