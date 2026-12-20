/** Pure scan-pipeline state: the progress shape, the SSE reducer, and aggregation. Hook-free so
 *  the reducer and aggregation are unit-testable; the hooks that drive them live in `use-scan.ts`. */

import type { SsePayload } from "@/hooks/use-event-source";
import { strings } from "@/lib/strings";

/** The scan's lifecycle: walk is the only blocking phase. */
export type ScanPhase = "idle" | "walk" | "complete";

export interface ScanProgressState {
  phase: ScanPhase;
  /** Set when the scan was cancelled instead of completing. */
  cancelled?: boolean;
  filesFound?: number;
  /** Probe counters — arrive after scan.completed. */
  probeDone?: number;
  probeTotal?: number;
  probeFailed?: number;
  /** Terminal marker for the probe pool (set only on the terminal event or cancellation). */
  probeRunComplete?: boolean;
  /** Persisted pool status resolved from the library snapshot; `undefined` on raw SSE ticker state. */
  enrichRunning?: boolean;
  probeRunning?: boolean;
  /** Enrichment counters — arrive after scan.completed. */
  enrichDone?: number;
  enrichTotal?: number;
  enrichFailed?: number;
  /** Episodes written by a show-first (TV) enrichment run. Such a library enqueues one
   *  Show task per show and zero Item tasks, so `enrichTotal` stays 0 — this is the real signal. */
  enrichEpisodesWritten?: number;
  /** Show-first run: shows enriched so far, which the item counters cannot show. */
  enrichShowsDone?: number;
  enrichShowsFailed?: number;
  /** Terminal marker: `true` once the run published its final event (`run_complete`).
   *  A show-first run reports `done=0/total=0` on every tick, so the UI needs this to tell the last tick from the first. */
  enrichRunComplete?: boolean;
  durationSecs?: number;
  /** Epoch-ms when each phase first reported activity, so elapsed time is per-phase rather than one opaque bar. */
  enrichStartedAt?: number;
  probeStartedAt?: number;
  issues?: number;
  enrichmentFailures?: number;
  enrichmentFailedPaths?: string[];
  itemsAdded?: number;
  itemsEnriched?: number;
}

export const INITIAL_SCAN_STATE: ScanProgressState = { phase: "idle" };

/** Runtime guard for localStorage payloads: localStorage is a trust boundary, so a
 *  valid-JSON/wrong-shape payload must not flow into scan state. `phase` is the required
 *  discriminator; counters are type-normalized downstream. */
export function isScanProgressState(value: unknown): value is ScanProgressState {
  if (typeof value !== "object" || value === null) return false;
  const candidate = value as Record<string, unknown>;
  return candidate.phase === "idle" || candidate.phase === "walk" || candidate.phase === "complete";
}

/** Live elapsed wall-clock seconds for a phase, or `0` when it never started. */
export function phaseElapsedSeconds(startedAt: number | undefined): number {
  if (startedAt === undefined) return 0;
  return Math.max(0, Math.round((Date.now() - startedAt) / 1000));
}

/** Compact "1m 5s"-style label for a seconds value (no zero-padding). */
export function formatElapsed(seconds: number): string {
  const { minute, second } = strings.units;
  if (seconds < 60) return `${seconds}${second}`;
  return `${Math.floor(seconds / 60)}${minute} ${seconds % 60}${second}`;
}

/** Per-phase elapsed labels, `undefined` until the phase has actually begun so a fresh "0s"
 *  never renders. Shared by the admin library card and the setup wizard. */
export function phasesElapsed(state: {
  enrichStartedAt?: number;
  probeStartedAt?: number;
}): { enrichElapsed?: string; probeElapsed?: string } {
  const each = (startedAt: number | undefined): string | undefined => {
    const secs = phaseElapsedSeconds(startedAt);
    return secs > 0 ? formatElapsed(secs) : undefined;
  };
  return {
    enrichElapsed: each(state.enrichStartedAt),
    probeElapsed: each(state.probeStartedAt),
  };
}

function num(value: unknown): number | undefined {
  return typeof value === "number" ? value : undefined;
}

/** Parse an SSE payload field into a string array. `payload` is untyped JSON from the
 *  server, so junk entries are dropped rather than trusted. */
function parseStringArray(value: unknown): string[] | undefined {
  if (!Array.isArray(value)) return undefined;
  return value.filter((entry): entry is string => typeof entry === "string");
}

/** True when the state describes a show-first (TV) enrichment run — zero item tasks
 *  (`enrichTotal` 0) with an episodes-written signal present. Shared by the library card,
 *  scan row, and setup wizard so the enrichment line renders identically everywhere. */
export function isShowFirstRun(state: {
  enrichTotal?: number;
  enrichEpisodesWritten?: number;
}): boolean {
  return (state.enrichTotal ?? 0) === 0 && state.enrichEpisodesWritten !== undefined;
}

export function isBackgroundProcessing(state: {
  enrichDone?: number;
  enrichTotal?: number;
  enrichEpisodesWritten?: number;
  enrichRunComplete?: boolean;
  enrichRunning?: boolean;
  probeDone?: number;
  probeTotal?: number;
  probeRunComplete?: boolean;
  probeRunning?: boolean;
  phase?: unknown;
}): boolean {
  const enrichActive =
    state.enrichRunning === true ||
    (state.enrichRunning !== false &&
      ((state.enrichTotal ?? 0) > 0 || isShowFirstRun(state)) &&
      state.enrichRunComplete !== true);
  const probeActive =
    state.probeRunning === true ||
    (state.probeRunning !== false &&
      (state.probeTotal ?? 0) > 0 &&
      state.probeRunComplete !== true);
  return enrichActive || probeActive;
}

/** Persisted library fields needed to resolve completion authoritatively. */
export interface LibraryScanSnapshot {
  scan_status?: string;
  enrichment_status?: string;
  probe_status?: string;
  enrichment_done?: number;
  enrichment_total?: number;
  enrichment_failed?: number;
  enrichment_episodes_written?: number;
  probe_done?: number;
  probe_total?: number;
  probe_failed?: number;
  last_scan_at?: number | null;
}

function isTerminalPoolStatus(status: string | undefined): boolean {
  return status === "done" || status === "cancelled";
}

/**
 * Merge live/persisted ticker state with the persisted library snapshot. The
 * snapshot is authoritative for pool completion: terminal statuses win over
 * stale ticker activity, running statuses keep the aggregate in progress even
 * when no live counters have arrived, and terminal counters replace interim
 * ticker numbers. SSE remains a hint, not durable state.
 */
export function resolveScanProgress(
  state: ScanProgressState,
  library: LibraryScanSnapshot,
): ScanProgressState {
  let phase = state.phase;
  const scanRunning = library.scan_status === "scanning";
  const enrichStatus = library.enrichment_status;
  const probeStatus = library.probe_status;

  if (scanRunning) {
    phase = "walk";
  } else if (
    library.scan_status === "idle" &&
    library.last_scan_at != null &&
    state.phase === "idle"
  ) {
    // Only synthesize completion for an idle ticker; a live walk tick from a
    // rescan must not be overwritten by a lagging idle snapshot.
    phase = "complete";
  }

  let enrichDone = state.enrichDone;
  let enrichTotal = state.enrichTotal;
  let enrichFailed = state.enrichFailed;
  let enrichEpisodesWritten = state.enrichEpisodesWritten;
  let enrichRunComplete = state.enrichRunComplete;
  let enrichRunning = state.enrichRunning;
  if (isTerminalPoolStatus(enrichStatus)) {
    enrichRunComplete = true;
    enrichRunning = false;
    enrichDone = library.enrichment_done ?? enrichDone;
    enrichTotal = library.enrichment_total ?? enrichTotal;
    enrichFailed = library.enrichment_failed ?? enrichFailed;
    enrichEpisodesWritten = library.enrichment_episodes_written ?? enrichEpisodesWritten;
  } else if (enrichStatus === "running") {
    enrichRunComplete = false;
    enrichRunning = true;
    if (enrichTotal === undefined && enrichEpisodesWritten === undefined) {
      enrichDone = library.enrichment_done ?? 0;
      enrichTotal = library.enrichment_total ?? 0;
      enrichFailed = library.enrichment_failed ?? 0;
      enrichEpisodesWritten = library.enrichment_episodes_written ?? 0;
    }
  }

  let probeDone = state.probeDone;
  let probeTotal = state.probeTotal;
  let probeFailed = state.probeFailed;
  let probeRunComplete = state.probeRunComplete;
  let probeRunning = state.probeRunning;
  if (isTerminalPoolStatus(probeStatus)) {
    probeRunComplete = true;
    probeRunning = false;
    probeDone = library.probe_done ?? probeDone;
    probeTotal = library.probe_total ?? probeTotal;
    probeFailed = library.probe_failed ?? probeFailed;
  } else if (probeStatus === "running") {
    probeRunComplete = false;
    probeRunning = true;
    if (probeTotal === undefined) {
      probeDone = library.probe_done ?? 0;
      probeTotal = library.probe_total ?? 0;
      probeFailed = library.probe_failed ?? 0;
    }
  }

  const anyPoolRunning = enrichStatus === "running" || probeStatus === "running";
  const persistedCancelled =
    !scanRunning &&
    !anyPoolRunning &&
    (enrichStatus === "cancelled" || probeStatus === "cancelled");
  const cancelled = state.cancelled === true || persistedCancelled;
  if (persistedCancelled) phase = "complete";

  return {
    ...state,
    phase,
    cancelled,
    enrichDone,
    enrichTotal,
    enrichFailed,
    enrichEpisodesWritten,
    enrichRunComplete,
    enrichRunning,
    probeDone,
    probeTotal,
    probeFailed,
    probeRunComplete,
    probeRunning,
  };
}

/** Busy gate for card/row: persisted terminal statuses win over stale ticker activity. */
export function isLibraryBackgroundActive(
  ticker: ScanProgressState | undefined,
  library: LibraryScanSnapshot,
): boolean {
  return isBackgroundProcessing(resolveScanProgress(ticker ?? INITIAL_SCAN_STATE, library));
}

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
        cancelled: false,
        durationSecs: num(payload.duration_secs),
        issues: scan?.issues?.length,
        itemsAdded: num(scan?.files_inserted),
      };
    }
    // A cancel landing during the phase-2 DB apply can emit scan.cancelled
    // followed by scan.completed for the committed walk; both are terminal.
    case "scan.cancelled":
      return {
        ...state,
        phase: "complete",
        cancelled: true,
        enrichRunComplete: true,
        probeRunComplete: true,
      };
    case "probe.batch_progress": {
      const done = num(payload.done);
      const total = num(payload.total);
      return {
        ...state,
        probeStartedAt: state.probeStartedAt ?? Date.now(),
        probeDone: done,
        probeTotal: total,
        probeFailed: num(payload.failed),
        // Only the explicit terminal tick marks the run complete; done==total
        // can occur while the accepted batch is still finishing.
        probeRunComplete: state.probeRunComplete === true || payload.run_complete === true,
      };
    }
    case "enrichment.progress":
      return {
        ...state,
        enrichStartedAt: state.enrichStartedAt ?? Date.now(),
        enrichDone: num(payload.done),
        enrichTotal: num(payload.total),
        enrichFailed: num(payload.failed),
        enrichEpisodesWritten: num(payload.episodes_written),
        enrichShowsDone: num(payload.shows_done),
        enrichShowsFailed: num(payload.shows_failed),
        // Item counters can reach done==total while show tasks still run, so
        // only the explicit terminal tick finishes the pool.
        enrichRunComplete: state.enrichRunComplete === true || payload.run_complete === true,
        enrichmentFailedPaths: parseStringArray(payload.failed_paths),
      };
    default:
      return state;
  }
}

/** Aggregate phase: `complete` only when every library is complete and no background
 *  pools are still processing — `finishing` covers the gap. */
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

/** Earliest epoch-ms across states, so an aggregate phase reports the first library that entered it. */
function minEpoch(
  states: readonly ScanProgressState[],
  pick: (state: ScanProgressState) => number | undefined,
): number | undefined {
  const values = states.map(pick).filter((value): value is number => value !== undefined);
  return values.length > 0 ? Math.min(...values) : undefined;
}

export function aggregateScanProgress(states: readonly ScanProgressState[]): AggregateScanProgress {
  if (states.length === 0) return { ...INITIAL_SCAN_STATE };
  const allComplete = states.every((state) => state.phase === "complete");
  const anyWalking = states.some((state) => state.phase === "walk");
  const anyProcessing = states.some((state) => isBackgroundProcessing(state));
  const phase: AggregateScanPhase =
    allComplete && !anyProcessing
      ? "complete"
      : anyWalking
        ? "walk"
        : allComplete
          ? "finishing"
          : "idle";
  return {
    phase,
    cancelled: allComplete && states.some((state) => state.cancelled === true),
    filesFound: sumValues(states, (state) => state.filesFound),
    probeDone: sumValues(states, (state) => state.probeDone),
    probeTotal: sumValues(states, (state) => state.probeTotal),
    enrichDone: sumValues(states, (state) => state.enrichDone),
    enrichTotal: sumValues(states, (state) => state.enrichTotal),
    enrichFailed: sumValues(states, (state) => state.enrichFailed),
    enrichEpisodesWritten: sumValues(states, (state) => state.enrichEpisodesWritten),
    itemsAdded: sumValues(states, (state) => state.itemsAdded),
    itemsEnriched: sumValues(states, (state) => state.itemsEnriched),
    issues: sumValues(states, (state) => state.issues),
    enrichmentFailures: sumValues(states, (state) => state.enrichmentFailures),
    enrichStartedAt: minEpoch(states, (s) => s.enrichStartedAt),
    probeStartedAt: minEpoch(states, (s) => s.probeStartedAt),
    enrichmentFailedPaths: (() => {
      const paths = states.flatMap((state) => state.enrichmentFailedPaths ?? []);
      return paths.length > 0 ? paths : undefined;
    })(),
  };
}
