import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, waitFor } from "@testing-library/react";
import { useQuery } from "@tanstack/react-query";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { FakeEventSource } from "@/test/mocks/event-source";
import { FakeLocalStorage } from "@/test/mocks/local-storage";
import { renderHookWithProvider } from "@/test/render-page";
import {
  INITIAL_SCAN_STATE,
  aggregateScanProgress,
  formatElapsed,
  isBackgroundProcessing,
  phaseElapsedSeconds,
  phasesElapsed,
  scanReducer,
} from "@/hooks/scan-state";
import { loadScanProgress, saveScanProgress } from "@/hooks/scan-persistence";
import { useScanProgress, useScansProgress, useStartScan } from "@/hooks/use-scan";
import { libraryKeys } from "@/lib/query-keys";
import { apiOk } from "@/test/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const scanPostMock = mocks("libraries.scan.post");

beforeEach(() => {
  scanPostMock.mockReset();
});

describe("scanReducer", () => {
  it("follows walk → complete lifecycle; pool events update counters without changing phase", () => {
    const started = scanReducer(INITIAL_SCAN_STATE, { event: "scan.started" });
    expect(started.phase).toBe("walk");

    const walking = scanReducer(started, { event: "scan.walk_progress", files_found: 150 });
    expect(walking.phase).toBe("walk");
    expect(walking.filesFound).toBe(150);

    // Pool events arrive during/after walk — they update counters, not the phase.
    const withProbe = scanReducer(walking, { event: "probe.batch_progress", done: 5, total: 10 });
    expect(withProbe.phase).toBe("walk");
    expect(withProbe.probeDone).toBe(5);
    expect(withProbe.probeTotal).toBe(10);

    const withEnrich = scanReducer(withProbe, { event: "enrichment.progress", done: 3, total: 10, failed: 1 });
    expect(withEnrich.phase).toBe("walk");
    expect(withEnrich.enrichDone).toBe(3);
    expect(withEnrich.enrichTotal).toBe(10);
    expect(withEnrich.enrichFailed).toBe(1);

    const done = scanReducer(withEnrich, {
      event: "scan.completed",
      duration_secs: 9,
      scan: { issues: [{ path: "/a.mkv", message: "unreadable" }], files_inserted: 120 },
    });
    expect(done.phase).toBe("complete");
    expect(done.durationSecs).toBe(9);
    expect(done.issues).toBe(1);
    expect(done.itemsAdded).toBe(120);
  });

  it("keeps the current state for unrelated events", () => {
    const state = scanReducer(INITIAL_SCAN_STATE, { event: "stream.started" });
    expect(state).toEqual(INITIAL_SCAN_STATE);
  });

  it("captures trickplay_enqueued from scan.completed", () => {
    const done = scanReducer(INITIAL_SCAN_STATE, {
      event: "scan.completed",
      duration_secs: 5,
      scan: { issues: [], files_inserted: 17 },
      trickplay_enqueued: 17,
    });
    expect(done.phase).toBe("complete");
    expect(done.trickplayQueued).toBe(17);
  });

  it("updates trickplay progress from batch_progress events", () => {
    // scan.completed sets the queued anchor.
    const afterScan = scanReducer(INITIAL_SCAN_STATE, {
      event: "scan.completed",
      scan: { issues: [] },
      trickplay_enqueued: 17,
    });
    const state = scanReducer(afterScan, {
      event: "trickplay.batch_progress",
      done: 8,
      total: 10,
      generated: 6,
      already_fresh: 2,
      failed: 1,
    });
    expect(state.phase).toBe("complete");
    expect(state.trickplayDone).toBe(8);
    expect(state.trickplayTotal).toBe(17); // anchored to queued, not batch total
    expect(state.trickplayFailed).toBe(1);
  });

  it("increments trickplayDone from generated events", () => {
    let state = scanReducer(INITIAL_SCAN_STATE, {
      event: "trickplay.batch_progress",
      done: 5,
      total: 17,
    });
    state = scanReducer(state, { event: "trickplay.generated" });
    expect(state.trickplayDone).toBe(6);
  });

  it("caps trickplayDone at total from generated events", () => {
    const state = scanReducer(
      { phase: "complete", trickplayDone: 17, trickplayTotal: 17 },
      { event: "trickplay.generated" },
    );
    expect(state.trickplayDone).toBe(17);
  });

  it("never regresses trickplayTotal", () => {
    const afterScan = scanReducer(INITIAL_SCAN_STATE, {
      event: "scan.completed",
      scan: { issues: [] },
      trickplay_enqueued: 17,
    });
    expect(afterScan.trickplayQueued).toBe(17);

    const first = scanReducer(afterScan, {
      event: "trickplay.batch_progress",
      done: 10,
      total: 17,
    });
    expect(first.trickplayTotal).toBe(17);

    const second = scanReducer(first, {
      event: "trickplay.batch_progress",
      done: 12,
      total: 14,
    });
    expect(second.trickplayTotal).toBe(17);
  });

  it("handles a page-refresh scenario where scan.completed was missed", () => {
    // On page refresh, localStorage restores the state from before the
    // refresh. SSE events resume, but scan.completed was already published
    // and won't be replayed. Phase should already be "complete" from
    // the persisted state, and pool events just update counters.
    const freshState = {
      phase: "complete" as const,
      itemsAdded: 17,
      enrichTotal: 17,
      enrichDone: 10,
      probeTotal: 15,
      probeDone: 12,
    };

    // A probe event arrives post-refresh — should not change phase.
    const afterProbe = scanReducer(freshState, {
      event: "probe.batch_progress",
      done: 13,
      total: 15,
    });
    expect(afterProbe.phase).toBe("complete");
    expect(afterProbe.probeDone).toBe(13);

    // An enrichment event arrives — same.
    const afterEnrich = scanReducer(afterProbe, {
      event: "enrichment.progress",
      done: 14,
      total: 17,
    });
    expect(afterEnrich.phase).toBe("complete");
    expect(afterEnrich.enrichDone).toBe(14);
  });

  it("resets all pool counters on scan.started for a fresh scan", () => {
    // Simulate a previous scan that left counters.
    const afterFirst = scanReducer(INITIAL_SCAN_STATE, {
      event: "scan.completed",
      scan: { issues: [], files_inserted: 17 },
    });
    const withProgress = scanReducer(afterFirst, {
      event: "enrichment.progress",
      done: 10,
      total: 17,
      failed: 2,
    });
    expect(withProgress.enrichDone).toBe(10);
    expect(withProgress.enrichFailed).toBe(2);

    // A new scan starts — counters must reset.
    const fresh = scanReducer(withProgress, { event: "scan.started" });
    expect(fresh.phase).toBe("walk");
    expect(fresh.enrichDone).toBeUndefined();
    expect(fresh.enrichTotal).toBeUndefined();
    expect(fresh.enrichFailed).toBeUndefined();
    expect(fresh.probeDone).toBeUndefined();
    expect(fresh.trickplayDone).toBeUndefined();
    expect(fresh.enrichmentFailedPaths).toBeUndefined();
  });

  it("anchors trickplayTotal to live batch_progress total when trickplayQueued is 0", () => {
    // In the async-pool architecture trickplayQueued is always 0 — the
    // live batch_progress total (tp + pen) is the authoritative count.
    const afterScan = scanReducer(INITIAL_SCAN_STATE, {
      event: "scan.completed",
      scan: { issues: [] },
      trickplay_enqueued: 0,
    });
    expect(afterScan.trickplayQueued).toBe(0);

    const state = scanReducer(afterScan, {
      event: "trickplay.batch_progress",
      done: 7,
      total: 15,
    });
    expect(state.trickplayTotal).toBe(15);
    expect(state.trickplayDone).toBe(7);
  });

  it("captures probeFailed from probe.batch_progress", () => {
    const state = scanReducer(INITIAL_SCAN_STATE, {
      event: "probe.batch_progress",
      done: 10,
      total: 15,
      failed: 2,
    });
    expect(state.probeDone).toBe(10);
    expect(state.probeTotal).toBe(15);
    expect(state.probeFailed).toBe(2);
  });

  it("captures enrichmentFailedPaths from enrichment.progress", () => {
    const state = scanReducer(INITIAL_SCAN_STATE, {
      event: "enrichment.progress",
      done: 8,
      total: 17,
      failed: 2,
      failed_paths: ["/media/movies/Example Title (2020)/Example Title.mp4", "/media/tv/Corrupt S01/Corrupt S01E01.mkv"],
    });
    expect(state.enrichFailed).toBe(2);
    expect(state.enrichmentFailedPaths).toEqual([
      "/media/movies/Example Title (2020)/Example Title.mp4",
      "/media/tv/Corrupt S01/Corrupt S01E01.mkv",
    ]);
  });

  it("handles missing failed_paths gracefully", () => {
    const state = scanReducer(INITIAL_SCAN_STATE, {
      event: "enrichment.progress",
      done: 5,
      total: 10,
      failed: 0,
    });
    expect(state.enrichFailed).toBe(0);
    expect(state.enrichmentFailedPaths).toBeUndefined();
  });

  it("captures episodes_written from a show-first (TV) run and leaves item counters at 0", () => {
    // D7: a TV library enqueues zero episode Item tasks, so a progress tick
    // carries done=0/total=0 with the episodes-written count as the signal.
    const state = scanReducer(INITIAL_SCAN_STATE, {
      event: "enrichment.progress",
      done: 0,
      total: 0,
      failed: 0,
      episodes_written: 7,
    });
    expect(state.enrichTotal).toBe(0);
    expect(state.enrichEpisodesWritten).toBe(7);
    expect(state.enrichRunComplete).toBe(false);
  });

  it("captures shows_done and shows_failed from a show-first run (Issue 4)", () => {
    // A TV run's real failure rate lives on the show counters, not the item
    // counters (which stay 0 for a show-first run).
    const state = scanReducer(INITIAL_SCAN_STATE, {
      event: "enrichment.progress",
      done: 0,
      total: 0,
      failed: 0,
      episodes_written: 120,
      shows_done: 14,
      shows_failed: 2,
    });
    expect(state.enrichShowsDone).toBe(14);
    expect(state.enrichShowsFailed).toBe(2);
  });

  it("leaves shows counters undefined when the payload omits them", () => {
    const state = scanReducer(INITIAL_SCAN_STATE, {
      event: "enrichment.progress",
      done: 3,
      total: 17,
      failed: 0,
    });
    expect(state.enrichShowsFailed).toBeUndefined();
  });

  it("captures the run_complete terminal marker from a final enrichment tick", () => {
    // The finalize path publishes ONE terminal tick (run_complete=true) so a
    // show-first run can flip from active to done without item counters.
    const state = scanReducer(INITIAL_SCAN_STATE, {
      event: "enrichment.progress",
      done: 0,
      total: 0,
      failed: 0,
      episodes_written: 7,
      run_complete: true,
    });
    expect(state.enrichRunComplete).toBe(true);
    // A later scan resets the marker along with every other counter.
    const restarted = scanReducer(state, { event: "scan.started" });
    expect(restarted.enrichRunComplete).toBeUndefined();
    expect(restarted.enrichEpisodesWritten).toBeUndefined();
  });

  it("leaves enrichEpisodesWritten undefined when the payload omits it", () => {
    const state = scanReducer(INITIAL_SCAN_STATE, {
      event: "enrichment.progress",
      done: 3,
      total: 17,
      failed: 0,
    });
    expect(state.enrichEpisodesWritten).toBeUndefined();
  });

  it("latches each phase's start timestamp on its first event (Part 3 elapsed)", () => {
    // First probe event captures the start; a later one must NOT move it.
    const firstProbe = scanReducer(INITIAL_SCAN_STATE, {
      event: "probe.batch_progress",
      done: 1,
      total: 10,
      failed: 0,
    });
    expect(firstProbe.probeStartedAt).toBeTypeOf("number");
    const probeStart = firstProbe.probeStartedAt;
    const secondProbe = scanReducer(firstProbe, {
      event: "probe.batch_progress",
      done: 5,
      total: 10,
      failed: 0,
    });
    expect(secondProbe.probeStartedAt).toBe(probeStart);

    // Enrichment and trickplay each get their own independent start.
    const withEnrich = scanReducer(INITIAL_SCAN_STATE, {
      event: "enrichment.progress",
      done: 1,
      total: 10,
      failed: 0,
    });
    expect(withEnrich.enrichStartedAt).toBeTypeOf("number");
    const withTrick = scanReducer(INITIAL_SCAN_STATE, {
      event: "trickplay.batch_progress",
      done: 1,
      total: 10,
      generated: 1,
      already_fresh: 0,
      failed: 0,
    });
    expect(withTrick.trickplayStartedAt).toBeTypeOf("number");
  });
});

describe("phase elapsed helpers (Part 3)", () => {
  it("phaseElapsedSeconds returns 0 when a phase never started", () => {
    expect(phaseElapsedSeconds(undefined)).toBe(0);
  });

  it("phaseElapsedSeconds reports the seconds since the start epoch", () => {
    vi.useFakeTimers();
    vi.setSystemTime(5_000);
    expect(phaseElapsedSeconds(4_000)).toBe(1);
    expect(phaseElapsedSeconds(5_000)).toBe(0);
    vi.useRealTimers();
  });

  it("formatElapsed renders minutes + seconds, never zero-padded", () => {
    expect(formatElapsed(0)).toBe("0s");
    expect(formatElapsed(59)).toBe("59s");
    expect(formatElapsed(60)).toBe("1m 0s");
    expect(formatElapsed(125)).toBe("2m 5s");
    expect(formatElapsed(3_600)).toBe("60m 0s");
  });

  it("phasesElapsed omits phases that have not begun", () => {
    expect(phasesElapsed({})).toEqual({
      enrichElapsed: undefined,
      probeElapsed: undefined,
      trickplayElapsed: undefined,
    });
    vi.useFakeTimers();
    vi.setSystemTime(10_000);
    expect(phasesElapsed({ enrichStartedAt: 9_000 })).toEqual({
      enrichElapsed: "1s",
      probeElapsed: undefined,
      trickplayElapsed: undefined,
    });
    vi.useRealTimers();
  });
});

describe("isBackgroundProcessing", () => {
  it("is false when no pools have reported totals", () => {
    expect(isBackgroundProcessing({ phase: "idle" })).toBe(false);
    expect(isBackgroundProcessing({ phase: "complete" })).toBe(false);
  });

  it("is true when enrichment is still running", () => {
    expect(isBackgroundProcessing({ phase: "complete", enrichTotal: 100, enrichDone: 50 })).toBe(true);
  });

  it("is false when all pools are done", () => {
    expect(isBackgroundProcessing({ phase: "complete", enrichTotal: 100, enrichDone: 100, probeTotal: 50, probeDone: 50 })).toBe(false);
  });

  it("is true when trickplay is still running", () => {
    expect(isBackgroundProcessing({ phase: "complete", trickplayQueued: 17, trickplayDone: 12, trickplayTotal: 17 })).toBe(true);
  });

  it("is true when trickplay is active even with trickplayQueued=0 (async-pool architecture)", () => {
    // trickplayQueued is always 0 now — trickplay is fed by probe.
    // The gate should be trickplayTotal > 0, not trickplayQueued > 0.
    expect(isBackgroundProcessing({ phase: "complete", trickplayDone: 7, trickplayTotal: 15 })).toBe(true);
  });

  it("is false when all three pools are complete (triggers localStorage cleanup)", () => {
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichDone: 17,
        enrichTotal: 17,
        probeDone: 15,
        probeTotal: 15,
        trickplayDone: 14,
        trickplayTotal: 14,
      }),
    ).toBe(false);
  });

  it("is true for a show-first (TV) run that has reported episodes written", () => {
    // A TV library enqueues one Show task per show and zero episode Item
    // tasks, so enrichTotal stays 0 — the episodes-written count is the run's
    // only signal (D7). A reported count means the run is still active.
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichTotal: 0,
        enrichDone: 0,
        enrichEpisodesWritten: 12,
      }),
    ).toBe(true);
  });

  it("is false for a show-first run once its terminal tick arrives", () => {
    // `run_complete` is the terminal marker: without it, the show-first gate
    // above would treat the run as active forever (the item counters stay
    // 0/0, so done>=total can never flip it).
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichTotal: 0,
        enrichDone: 0,
        enrichEpisodesWritten: 12,
        enrichRunComplete: true,
      }),
    ).toBe(false);
  });

  it("is false before a show-first run has reported any episodes", () => {
    // No episodes written yet (or an all-already-fresh re-scan that enqueued
    // zero work): the library row's status is the API authority, not the
    // ticker.
    expect(isBackgroundProcessing({ phase: "complete", enrichTotal: 0 })).toBe(false);
  });
});

describe("aggregateScanProgress", () => {
  it("returns idle for no libraries", () => {
    expect(aggregateScanProgress([])).toEqual({ ...INITIAL_SCAN_STATE });
  });

  it("shows walk when any library is walking", () => {
    const state = aggregateScanProgress([
      { phase: "walk", filesFound: 100 },
      { phase: "complete", probeDone: 10, probeTotal: 20, enrichTotal: 20, enrichDone: 20 },
    ]);
    expect(state.phase).toBe("walk");
    expect(state.filesFound).toBe(100);
  });

  it("shows finishing when complete but background pools still processing", () => {
    const state = aggregateScanProgress([
      { phase: "complete", enrichTotal: 100, enrichDone: 50 },
    ]);
    expect(state.phase).toBe("finishing");
  });

  it("is complete only when all libraries are complete and no pools are processing", () => {
    const state = aggregateScanProgress([
      { phase: "complete", itemsAdded: 100, enrichTotal: 100, enrichDone: 100, probeTotal: 50, probeDone: 50 },
      { phase: "complete", itemsAdded: 42 },
    ]);
    expect(state.phase).toBe("complete");
    expect(state.itemsAdded).toBe(142);
  });

  it("sums enrichment counters across libraries", () => {
    const state = aggregateScanProgress([
      { phase: "complete", enrichDone: 20, enrichTotal: 100, enrichFailed: 1 },
      { phase: "complete", enrichDone: 5, enrichTotal: 20 },
    ]);
    expect(state.enrichDone).toBe(25);
    expect(state.enrichTotal).toBe(120);
    expect(state.enrichFailed).toBe(1);
  });

  it("sums trickplay counters across libraries", () => {
    const state = aggregateScanProgress([
      { phase: "complete", trickplayQueued: 17, trickplayDone: 17, trickplayTotal: 17, trickplayFailed: 1 },
      { phase: "complete", trickplayQueued: 8, trickplayDone: 8, trickplayTotal: 8 },
    ]);
    expect(state.phase).toBe("complete");
    expect(state.trickplayQueued).toBe(25);
    expect(state.trickplayDone).toBe(25);
    expect(state.trickplayTotal).toBe(25);
    expect(state.trickplayFailed).toBe(1);
  });
});

describe("useStartScan", () => {
  it("calls the scan endpoint with the library id", async () => {
    scanPostMock.mockResolvedValue(apiOk({ library_id: "l1" }));

    const { result } = renderHookWithProvider(() => useStartScan());
    await result.current.mutateAsync("l1");

    expect(scanPostMock).toHaveBeenCalledWith("l1");
  });
});

describe("useScanProgress (API-first ticker, Step 9)", () => {
  beforeEach(() => {
    FakeEventSource.instances = [];
    vi.stubGlobal("EventSource", FakeEventSource);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("starts empty and never seeds from a stale localStorage snapshot", () => {
    // A pre-fix localStorage entry ("13 done, 17 total, complete") must be
    // inert: the card converges from the API, never from the ticker seed.
    FakeLocalStorage.reset();
    vi.stubGlobal("localStorage", FakeLocalStorage);
    localStorage.setItem(
      "mariner:scan:lib-1",
      JSON.stringify({ phase: "complete", enrichDone: 13, enrichTotal: 17 }),
    );

    const { result } = renderHookWithProvider(() => useScanProgress("lib-1"));
    expect(result.current).toBeUndefined();

    act(() => {
      FakeEventSource.instances[0].emit("scan.walk_progress", {
        library_id: "lib-1",
        files_found: 3,
      });
    });
    expect(result.current?.phase).toBe("walk");
    expect(result.current?.enrichDone).toBeUndefined();
  });

  it("invalidates the libraries query on a final enrichment event", async () => {
    const listGetMock = mocks("libraries.list.get");
    listGetMock.mockReset();
    listGetMock.mockResolvedValue(apiOk([]));

    const { result } = renderHookWithProvider(() => {
      useQuery({ queryKey: libraryKeys.all, queryFn: () => listGetMock() });
      return useScanProgress("lib-1");
    });

    await waitFor(() => expect(listGetMock).toHaveBeenCalledTimes(1));

    // Final enrichment event (done >= total) → invalidate → refetch.
    act(() => {
      FakeEventSource.instances[0].emit("enrichment.progress", {
        library_id: "lib-1",
        done: 17,
        total: 17,
        failed: 4,
      });
    });
    await waitFor(() => expect(listGetMock).toHaveBeenCalledTimes(2));
    expect(result.current?.enrichDone).toBe(17);
  });

  it("does not invalidate on a partial enrichment event", async () => {
    const listGetMock = mocks("libraries.list.get");
    listGetMock.mockReset();
    listGetMock.mockResolvedValue(apiOk([]));

    renderHookWithProvider(() => {
      useQuery({ queryKey: libraryKeys.all, queryFn: () => listGetMock() });
      return useScanProgress("lib-1");
    });

    await waitFor(() => expect(listGetMock).toHaveBeenCalledTimes(1));

    act(() => {
      FakeEventSource.instances[0].emit("enrichment.progress", {
        library_id: "lib-1",
        done: 10,
        total: 17,
        failed: 0,
      });
    });
    // Give a spurious invalidation a chance to fire.
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(listGetMock).toHaveBeenCalledTimes(1);
  });
});

describe("localStorage persistence (wizard + useStartScan)", () => {
  beforeEach(() => {
    FakeLocalStorage.reset();
    vi.stubGlobal("localStorage", FakeLocalStorage);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("loadScanProgress returns undefined for a missing key", () => {
    expect(loadScanProgress("no-such-library")).toBeUndefined();
  });

  it("loadScanProgress returns saved state", () => {
    saveScanProgress("lib-1", {
      phase: "complete",
      enrichDone: 10,
      enrichTotal: 17,
      itemsAdded: 17,
    });
    const restored = loadScanProgress("lib-1");
    expect(restored?.phase).toBe("complete");
    expect(restored?.enrichDone).toBe(10);
    expect(restored?.enrichTotal).toBe(17);
    expect(restored?.itemsAdded).toBe(17);
  });

  it("loadScanProgress returns undefined for corrupted JSON", () => {
    localStorage.setItem("mariner:scan:bad", "not-json");
    expect(loadScanProgress("bad")).toBeUndefined();
  });

  it("loadScanProgress returns undefined for valid JSON with the wrong shape (ADR-057)", () => {
    // A valid-JSON-wrong-shape payload must not flow into scan state — the
    // runtime guard rejects it before the cast.
    localStorage.setItem("mariner:scan:bad-shape", JSON.stringify({ phase: 42 }));
    expect(loadScanProgress("bad-shape")).toBeUndefined();

    localStorage.setItem("mariner:scan:not-object", JSON.stringify([1, 2, 3]));
    expect(loadScanProgress("not-object")).toBeUndefined();

    localStorage.setItem("mariner:scan:bad-phase", JSON.stringify({ phase: "walking" }));
    expect(loadScanProgress("bad-phase")).toBeUndefined();
  });

  it("useStartScan writes walk phase to localStorage on success", async () => {
    scanPostMock.mockResolvedValue(apiOk({ library_id: "l1" }));

    const { result, rerender } = renderHookWithProvider(() =>
      useStartScan(),
    );
    await result.current.mutateAsync("l1");
    rerender();

    const stored = JSON.parse(
      FakeLocalStorage.getItem("mariner:scan:l1")!,
    );
    expect(stored.phase).toBe("walk");
    expect(stored.filesFound).toBe(0);
  });

  it("isBackgroundProcessing returns false when all pools complete — triggers localStorage cleanup", () => {
    // This is the state that causes the cleanup branch in useScanProgress.
    const fullyDone = {
      phase: "complete" as const,
      enrichDone: 17,
      enrichTotal: 17,
      probeDone: 15,
      probeTotal: 15,
      trickplayDone: 14,
      trickplayTotal: 14,
    };
    expect(isBackgroundProcessing(fullyDone)).toBe(false);
  });

  it("scanReducer produces a state where isBackgroundProcessing returns false after all pools finish", () => {
    // Simulate the full lifecycle: walk → complete → pool events → all done.
    let state = scanReducer(INITIAL_SCAN_STATE, { event: "scan.started" });
    state = scanReducer(state, {
      event: "scan.completed",
      scan: { files_inserted: 17, issues: [] },
    });
    // Enrichment done.
    state = scanReducer(state, {
      event: "enrichment.progress",
      done: 17,
      total: 17,
      failed: 2,
    });
    // Probe done.
    state = scanReducer(state, {
      event: "probe.batch_progress",
      done: 15,
      total: 15,
    });
    // Trickplay done.
    state = scanReducer(state, {
      event: "trickplay.batch_progress",
      done: 14,
      total: 14,
    });

    expect(state.phase).toBe("complete");
    expect(isBackgroundProcessing(state)).toBe(false);
  });

  it("isBackgroundProcessing returns false when only enrichment runs (no probe/trickplay configured)", () => {
    // User disabled probe and trickplay in config — only enrichment pool spawned.
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichDone: 13,
        enrichTotal: 17,
        probeTotal: 0,
        trickplayTotal: 0,
      }),
    ).toBe(true);

    // Enrichment finishes — all done.
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichDone: 17,
        enrichTotal: 17,
        probeTotal: 0,
        trickplayTotal: 0,
      }),
    ).toBe(false);
  });

  it("isBackgroundProcessing returns false when probe runs but trickplay is disabled (no items enqueued)", () => {
    // Probe finished with all already_fresh — no trickplay tasks created.
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichDone: 17,
        enrichTotal: 17,
        probeDone: 17,
        probeTotal: 17,
        trickplayTotal: 0,
      }),
    ).toBe(false);
  });
});

describe("useScansProgress (wizard persistence throttle)", () => {
  beforeEach(() => {
    FakeEventSource.instances = [];
    vi.stubGlobal("EventSource", FakeEventSource);
    FakeLocalStorage.reset();
    vi.stubGlobal("localStorage", FakeLocalStorage);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it("persists at most once per ~2s window, with the latest state on the trailing flush", () => {
    vi.useFakeTimers();
    const setItemSpy = vi.spyOn(FakeLocalStorage, "setItem");
    try {
      const { result } = renderHookWithProvider(() => useScansProgress(["lib-1"]));

      act(() => {
        FakeEventSource.instances[0].emit("scan.started", { library_id: "lib-1" });
        FakeEventSource.instances[0].emit("scan.walk_progress", { library_id: "lib-1", files_found: 1 });
        FakeEventSource.instances[0].emit("scan.walk_progress", { library_id: "lib-1", files_found: 2 });
      });
      expect(result.current["lib-1"]?.phase).toBe("walk");
      expect(result.current["lib-1"]?.filesFound).toBe(2);

      // Leading-edge write from the first event; the two follow-ups inside
      // the window are staged, not written.
      expect(setItemSpy).toHaveBeenCalledTimes(1);

      act(() => {
        vi.advanceTimersByTime(2_000);
      });
      // Trailing flush wrote the latest staged state — a refresh at this
      // point restores filesFound 2, not the stale leading write.
      expect(setItemSpy).toHaveBeenCalledTimes(2);
      const stored = JSON.parse(FakeLocalStorage.getItem("mariner:scan:lib-1")!);
      expect(stored.filesFound).toBe(2);
    } finally {
      setItemSpy.mockRestore();
    }
  });

  it("flushes the latest state on unmount (refresh mid-scan)", () => {
    const setItemSpy = vi.spyOn(FakeLocalStorage, "setItem");
    try {
      const { unmount } = renderHookWithProvider(() => useScansProgress(["lib-1"]));

      act(() => {
        FakeEventSource.instances[0].emit("scan.started", { library_id: "lib-1" });
        FakeEventSource.instances[0].emit("scan.walk_progress", { library_id: "lib-1", files_found: 7 });
      });
      // Leading write from scan.started; the walk_progress is staged behind
      // a trailing timer that must not fire (we unmount first).
      expect(setItemSpy).toHaveBeenCalledTimes(1);
      expect(JSON.parse(FakeLocalStorage.getItem("mariner:scan:lib-1")!).filesFound).toBeUndefined();

      unmount();

      // Unmount flush persists the staged latest state.
      expect(setItemSpy).toHaveBeenCalledTimes(2);
      expect(JSON.parse(FakeLocalStorage.getItem("mariner:scan:lib-1")!).filesFound).toBe(7);
    } finally {
      setItemSpy.mockRestore();
    }
  });
});
