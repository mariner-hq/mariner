/**
 * Pure scan-pipeline state — the progress shape, the SSE reducer, and
 * aggregation. Hook-free so the reducer/aggregation are unit-testable and
 * reusable without a renderer; the hooks that drive them live in `use-scan.ts`.
 */

import type { SsePayload } from "@/hooks/use-event-source";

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
  /** Episodes written by a show-first (TV) enrichment run (D7). A TV library
   *  enqueues one Show task per show and zero episode Item tasks, so
   *  `enrichTotal` stays 0 — this count is the run's real signal. */
  enrichEpisodesWritten?: number;
  /** Shows successfully enriched by a show-first run (Issue 4 — show
   *  outcomes were previously invisible in the item counters). */
  enrichShowsDone?: number;
  /** Shows whose full-harvest enrichment failed or timed out (Issue 4). */
  enrichShowsFailed?: number;
  /** Terminal marker: `true` once the enrichment run published its final
   *  event (`run_complete` on `enrichment.progress`). A show-first (TV) run
   *  reports `done=0/total=0` on every tick, so without this flag the UI
   *  could not tell the last tick from the first. */
  enrichRunComplete?: boolean;
  /** Wall-clock pipeline duration in seconds (complete phase). */
  durationSecs?: number;
  /** Epoch-ms when each background phase first reported activity — used to
   *  show honest per-phase elapsed time instead of a single opaque bar. */
  enrichStartedAt?: number;
  probeStartedAt?: number;
  trickplayStartedAt?: number;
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

/** Runtime guard for localStorage payloads (ADR-057): localStorage is a trust
 *  boundary — `JSON.parse` yields any shape, and a valid-JSON-wrong-shape
 *  payload must not flow into scan state. `phase` is the required
 *  discriminator; the optional counters are type-normalized downstream
 *  (`num()`, `??` defaults), mirroring this module's defensive accessor style. */
export function isScanProgressState(value: unknown): value is ScanProgressState {
  if (typeof value !== "object" || value === null) return false;
  const candidate = value as Record<string, unknown>;
  return candidate.phase === "idle" || candidate.phase === "walk" || candidate.phase === "complete";
}

/** Live elapsed wall-clock seconds for a phase, from its first reported
 *  activity (`Date.now()` when `startedAt` is missing). Returns `0` when the
 *  phase never started. */
export function phaseElapsedSeconds(startedAt: number | undefined): number {
  if (startedAt === undefined) return 0;
  return Math.max(0, Math.round((Date.now() - startedAt) / 1000));
}

/** Compact "1m 5s"-style label for a seconds value (no zero-padding). */
export function formatElapsed(seconds: number): string {
  if (seconds < 60) return `${seconds}s`;
  return `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
}

/** The three per-phase elapsed labels for a scan-progress state, each only
 *  shown once the phase has actually begun (elapsed > 0) so a fresh "0s"
 *  suffix never renders. Pure + memo-friendly; shared by the admin library
 *  card and the setup wizard so the elapsed logic lives in one place.
 *  Returns `undefined` per-phase until that phase starts. */
export function phasesElapsed(state: {
  enrichStartedAt?: number;
  probeStartedAt?: number;
  trickplayStartedAt?: number;
}): { enrichElapsed?: string; probeElapsed?: string; trickplayElapsed?: string } {
  const each = (startedAt: number | undefined): string | undefined => {
    const secs = phaseElapsedSeconds(startedAt);
    return secs > 0 ? formatElapsed(secs) : undefined;
  };
  return {
    enrichElapsed: each(state.enrichStartedAt),
    probeElapsed: each(state.probeStartedAt),
    trickplayElapsed: each(state.trickplayStartedAt),
  };
}

function num(value: unknown): number | undefined {
  return typeof value === "number" ? value : undefined;
}

/** Parse an SSE payload field into a string array (or undefined when absent).
 *  Junk entries are dropped rather than trusted — `payload` is untyped JSON
 *  from the server, so a non-array or non-string entry must not flow through. */
function parseStringArray(value: unknown): string[] | undefined {
  if (!Array.isArray(value)) return undefined;
  return value.filter((entry): entry is string => typeof entry === "string");
}

/** True when the state describes a show-first (TV) enrichment run — zero item
 *  tasks (`enrichTotal` 0) with an episodes-written signal present (D7).
 *  Shared by the library card, scan row, and setup wizard so the enrichment
 *  line renders identically everywhere. */
export function isShowFirstRun(state: {
  enrichTotal?: number;
  enrichEpisodesWritten?: number;
}): boolean {
  return (state.enrichTotal ?? 0) === 0 && state.enrichEpisodesWritten !== undefined;
}

/** Whether any background pools are still processing items for this library. */
export function isBackgroundProcessing(state: {
  enrichDone?: number;
  enrichTotal?: number;
  enrichEpisodesWritten?: number;
  enrichRunComplete?: boolean;
  probeDone?: number;
  probeTotal?: number;
  trickplayDone?: number;
  trickplayTotal?: number;
  trickplayQueued?: number;
  phase?: unknown;
}): boolean {
  const enrichActive =
    (state.enrichTotal ?? 0) > 0 && (state.enrichDone ?? 0) < (state.enrichTotal ?? 0);
  // Show-first (TV) run: zero item tasks, so `enrichTotal` stays 0 and the
  // episodes-written count is the run's only signal (D7). A reported count
  // means the run is active — until its final event (enrichRunComplete).
  const showFirstActive =
    isShowFirstRun(state) && state.enrichRunComplete !== true;
  const probeActive =
    (state.probeTotal ?? 0) > 0 && (state.probeDone ?? 0) < (state.probeTotal ?? 0);
  const trickplayQueued = state.trickplayQueued ?? 0;
  const trickplayTotal = Math.max(state.trickplayTotal ?? 0, trickplayQueued);
  const trickplayActive =
    trickplayTotal > 0 && (state.trickplayDone ?? 0) < trickplayTotal;
  return enrichActive || showFirstActive || probeActive || trickplayActive;
}

/** Reduce one SSE payload into the scan progress state. */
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
        probeStartedAt: state.probeStartedAt ?? Date.now(),
        probeDone: num(payload.done),
        probeTotal: num(payload.total),
        probeFailed: num(payload.failed),
      };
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
        enrichRunComplete: payload.run_complete === true,
        enrichmentFailedPaths: parseStringArray(payload.failed_paths),
      };
    case "trickplay.batch_progress":
      return {
        ...state,
        trickplayStartedAt: state.trickplayStartedAt ?? Date.now(),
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

/** Earliest (smallest) epoch-ms across states, so an aggregate phase reports
 *  its true start (the first library that entered it). */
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
    trickplayQueued: sumValues(states, (state) => state.trickplayQueued),
    trickplayDone: sumValues(states, (state) => state.trickplayDone),
    trickplayTotal: sumValues(states, (state) => state.trickplayTotal),
    trickplayFailed: sumValues(states, (state) => state.trickplayFailed),
    enrichStartedAt: minEpoch(states, (s) => s.enrichStartedAt),
    probeStartedAt: minEpoch(states, (s) => s.probeStartedAt),
    trickplayStartedAt: minEpoch(states, (s) => s.trickplayStartedAt),
    enrichmentFailedPaths: (() => {
      const paths = states.flatMap((state) => state.enrichmentFailedPaths ?? []);
      return paths.length > 0 ? paths : undefined;
    })(),
  };
}
