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
  isLibraryBackgroundActive,
  phaseElapsedSeconds,
  phasesElapsed,
  resolveScanProgress,
  scanReducer,
} from "@/hooks/scan-state";
import { loadScanProgress, saveScanProgress } from "@/hooks/scan-persistence";
import { useScanProgress, useScansProgress, useStartScan } from "@/hooks/use-scan";
import { browseKeys, homeKeys, libraryKeys } from "@/lib/query-keys";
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

  it("marks the ticker complete and stops pool activity on scan.cancelled", () => {
    const walking = scanReducer(INITIAL_SCAN_STATE, { event: "scan.walk_progress", files_found: 12 });
    const withProbe = scanReducer(walking, {
      event: "probe.batch_progress",
      done: 1,
      total: 5,
    });
    const withPools = scanReducer(withProbe, {
      event: "enrichment.progress",
      done: 1,
      total: 5,
    });
    const cancelled = scanReducer(withPools, { event: "scan.cancelled" });
    expect(cancelled.phase).toBe("complete");
    expect(cancelled.enrichRunComplete).toBe(true);
    expect(cancelled.probeRunComplete).toBe(true);
    // Cancelled probes are not reported as completed.
    expect(cancelled.probeDone).toBe(1);
    expect(isBackgroundProcessing(cancelled)).toBe(false);
  });

  it("handles scan.cancelled followed by scan.completed for a committed scan", () => {
    const cancelled = scanReducer(INITIAL_SCAN_STATE, { event: "scan.cancelled" });
    const completed = scanReducer(cancelled, {
      event: "scan.completed",
      duration_secs: 4,
      scan: { issues: [], files_inserted: 7 },
    });
    expect(completed.phase).toBe("complete");
    expect(completed.durationSecs).toBe(4);
    expect(completed.itemsAdded).toBe(7);
    expect(isBackgroundProcessing(completed)).toBe(false);
  });

  it("keeps the current state for unrelated events", () => {
    const state = scanReducer(INITIAL_SCAN_STATE, { event: "stream.started" });
    expect(state).toEqual(INITIAL_SCAN_STATE);
  });

  it("handles a page-refresh scenario where scan.completed was missed", () => {
    // On refresh, localStorage restores the pre-refresh state; scan.completed
    // was already published and won't be replayed, so the phase stays complete.
    const freshState = {
      phase: "complete" as const,
      itemsAdded: 17,
      enrichTotal: 17,
      enrichDone: 10,
      probeTotal: 15,
      probeDone: 12,
    };

    const afterProbe = scanReducer(freshState, {
      event: "probe.batch_progress",
      done: 13,
      total: 15,
    });
    expect(afterProbe.phase).toBe("complete");
    expect(afterProbe.probeDone).toBe(13);

    const afterEnrich = scanReducer(afterProbe, {
      event: "enrichment.progress",
      done: 14,
      total: 17,
    });
    expect(afterEnrich.phase).toBe("complete");
    expect(afterEnrich.enrichDone).toBe(14);
  });

  it("resets all pool counters on scan.started for a fresh scan", () => {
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

    const fresh = scanReducer(withProgress, { event: "scan.started" });
    expect(fresh.phase).toBe("walk");
    expect(fresh.enrichDone).toBeUndefined();
    expect(fresh.enrichTotal).toBeUndefined();
    expect(fresh.enrichFailed).toBeUndefined();
    expect(fresh.probeDone).toBeUndefined();
    expect(fresh.enrichmentFailedPaths).toBeUndefined();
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

  it("does not mark probe complete when done===total without run_complete", () => {
    const running = scanReducer(INITIAL_SCAN_STATE, {
      event: "probe.batch_progress",
      done: 1000,
      total: 1000,
      failed: 0,
      run_complete: false,
    });
    expect(running.probeRunComplete).toBe(false);
    expect(isBackgroundProcessing(running)).toBe(true);

    const complete = scanReducer(running, {
      event: "probe.batch_progress",
      done: 1000,
      total: 1000,
      failed: 0,
      run_complete: true,
    });
    expect(complete.probeRunComplete).toBe(true);
    expect(isBackgroundProcessing(complete)).toBe(false);
  });

  it("does not mark enrichment complete when item counters reach total without run_complete", () => {
    const partial = scanReducer(INITIAL_SCAN_STATE, {
      event: "enrichment.progress",
      done: 345,
      total: 345,
      failed: 0,
      episodes_written: 2900,
      run_complete: false,
    });
    expect(partial.enrichRunComplete).toBe(false);
    expect(isBackgroundProcessing(partial)).toBe(true);

    const complete = scanReducer(partial, {
      event: "enrichment.progress",
      done: 345,
      total: 345,
      failed: 0,
      episodes_written: 2900,
      run_complete: true,
    });
    expect(complete.enrichRunComplete).toBe(true);
    expect(isBackgroundProcessing(complete)).toBe(false);
  });

  it("marks a scan cancelled when scan.cancelled arrives", () => {
    const state = scanReducer(INITIAL_SCAN_STATE, { event: "scan.cancelled" });
    expect(state.phase).toBe("complete");
    expect(state.cancelled).toBe(true);
    expect(isBackgroundProcessing(state)).toBe(false);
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
    // A TV library enqueues zero episode tasks, so done/total stay 0 and the
    // episodes-written count is the run's signal.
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
    // A TV run's failures live on the show counters; item counters stay 0.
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

    const withEnrich = scanReducer(INITIAL_SCAN_STATE, {
      event: "enrichment.progress",
      done: 1,
      total: 10,
      failed: 0,
    });
    expect(withEnrich.enrichStartedAt).toBeTypeOf("number");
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
    });
    vi.useFakeTimers();
    vi.setSystemTime(10_000);
    expect(phasesElapsed({ enrichStartedAt: 9_000 })).toEqual({
      enrichElapsed: "1s",
      probeElapsed: undefined,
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

  it("stays true when counters reach total without a terminal marker", () => {
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichTotal: 100,
        enrichDone: 100,
        probeTotal: 50,
        probeDone: 50,
      }),
    ).toBe(true);
  });

  it("is false when all pools are done with terminal markers", () => {
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichTotal: 100,
        enrichDone: 100,
        enrichRunComplete: true,
        probeTotal: 50,
        probeDone: 50,
        probeRunComplete: true,
      }),
    ).toBe(false);
  });

  it("is false when all pools are complete (triggers localStorage cleanup)", () => {
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichDone: 17,
        enrichTotal: 17,
        enrichRunComplete: true,
        probeDone: 15,
        probeTotal: 15,
        probeRunComplete: true,
      }),
    ).toBe(false);
  });

  it("stays true for enrichment when done===total but run_complete is false", () => {
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichTotal: 17,
        enrichDone: 17,
        enrichRunComplete: false,
      }),
    ).toBe(true);
  });

  it("stays true for probe when done===total but run_complete is false", () => {
    expect(
      isBackgroundProcessing({
        phase: "complete",
        probeTotal: 15,
        probeDone: 15,
        probeRunComplete: false,
      }),
    ).toBe(true);
  });

  it("is true for a show-first (TV) run that has reported episodes written", () => {
    // A TV library enqueues Show tasks and zero episode tasks, so enrichTotal
    // stays 0 and a reported episodes-written count means the run is active.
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
    // `run_complete` is the terminal marker: without it the show-first gate
    // above treats the run as active forever (done>=total can never flip 0/0).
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
    // No episodes yet (or an all-fresh re-scan): the library row's status is
    // the API authority, not the ticker.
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

  it("shows finishing when counters reach total without terminal markers", () => {
    const state = aggregateScanProgress([
      {
        phase: "complete",
        enrichTotal: 100,
        enrichDone: 100,
        probeTotal: 50,
        probeDone: 50,
      },
    ]);
    expect(state.phase).toBe("finishing");
  });

  it("is complete only when all libraries are complete and no pools are processing", () => {
    const state = aggregateScanProgress([
      {
        phase: "complete",
        itemsAdded: 100,
        enrichTotal: 100,
        enrichDone: 100,
        enrichRunComplete: true,
        probeTotal: 50,
        probeDone: 50,
        probeRunComplete: true,
      },
      { phase: "complete", itemsAdded: 42 },
    ]);
    expect(state.phase).toBe("complete");
    expect(state.itemsAdded).toBe(142);
  });

  it("propagates cancelled only when every library is terminal", () => {
    const cancelled = aggregateScanProgress([
      { phase: "complete", cancelled: true },
    ]);
    expect(cancelled.phase).toBe("complete");
    expect(cancelled.cancelled).toBe(true);

    const walking = aggregateScanProgress([
      { phase: "complete", cancelled: true },
      { phase: "walk" },
    ]);
    expect(walking.phase).toBe("walk");
    expect(walking.cancelled).toBe(false);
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
});

describe("resolveScanProgress (persisted snapshot + ticker)", () => {
  it("keeps a persisted running pool active even without live counters", () => {
    const resolved = resolveScanProgress(
      { ...INITIAL_SCAN_STATE, phase: "complete" },
      {
        scan_status: "idle",
        enrichment_status: "running",
        enrichment_done: 0,
        enrichment_total: 10,
        probe_status: "idle",
        last_scan_at: 100,
      },
    );
    expect(resolved.phase).toBe("complete");
    expect(isBackgroundProcessing(resolved)).toBe(true);
    expect(isLibraryBackgroundActive(undefined, {
      enrichment_status: "running",
      enrichment_total: 10,
    })).toBe(true);
  });

  it("keeps a persisted running probe active when counters are zero", () => {
    const resolved = resolveScanProgress(
      { ...INITIAL_SCAN_STATE, phase: "complete" },
      {
        scan_status: "idle",
        enrichment_status: "idle",
        probe_status: "running",
        probe_done: 0,
        probe_total: 0,
        last_scan_at: 100,
      },
    );
    expect(isBackgroundProcessing(resolved)).toBe(true);
  });

  it("lets a persisted terminal status win over stale active ticker state", () => {
    const ticker = scanReducer(INITIAL_SCAN_STATE, {
      event: "enrichment.progress",
      done: 5,
      total: 10,
    });
    const resolved = resolveScanProgress(ticker, {
      scan_status: "idle",
      enrichment_status: "done",
      enrichment_done: 10,
      enrichment_total: 10,
      enrichment_failed: 0,
      enrichment_episodes_written: 0,
      probe_status: "done",
      probe_done: 0,
      probe_total: 0,
      probe_failed: 0,
      last_scan_at: 100,
    });
    expect(resolved.enrichDone).toBe(10);
    expect(isBackgroundProcessing(resolved)).toBe(false);
    expect(isLibraryBackgroundActive(ticker, {
      enrichment_status: "done",
      enrichment_total: 10,
      enrichment_done: 10,
    })).toBe(false);
  });

  it("marks persisted cancelled pools cancelled and terminal", () => {
    const resolved = resolveScanProgress(
      { ...INITIAL_SCAN_STATE, phase: "complete" },
      {
        scan_status: "idle",
        enrichment_status: "cancelled",
        probe_status: "cancelled",
        probe_total: 5,
        probe_done: 2,
      },
    );
    expect(resolved.cancelled).toBe(true);
    expect(resolved.phase).toBe("complete");
    expect(isBackgroundProcessing(resolved)).toBe(false);
  });

  it("follows persisted scanning status into the walk phase", () => {
    const resolved = resolveScanProgress(INITIAL_SCAN_STATE, {
      scan_status: "scanning",
      enrichment_status: "idle",
      probe_status: "idle",
    });
    expect(resolved.phase).toBe("walk");
  });

  it("keeps a live walk tick over a lagging idle snapshot with a prior scan", () => {
    const walking = scanReducer(INITIAL_SCAN_STATE, { event: "scan.started" });
    const resolved = resolveScanProgress(walking, {
      scan_status: "idle",
      enrichment_status: "idle",
      probe_status: "idle",
      last_scan_at: 100,
    });
    expect(resolved.phase).toBe("walk");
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
    // A stale localStorage snapshot must be inert: the card converges from the
    // API, never from the ticker seed.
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

    act(() => {
      FakeEventSource.instances[0].emit("enrichment.progress", {
        library_id: "lib-1",
        done: 17,
        total: 17,
        failed: 4,
        run_complete: true,
      });
    });
    await waitFor(() => expect(listGetMock).toHaveBeenCalledTimes(2));
    expect(result.current?.enrichDone).toBe(17);
  });

  it("does not invalidate on done===total without run_complete", async () => {
    const listGetMock = mocks("libraries.list.get");
    listGetMock.mockReset();
    listGetMock.mockResolvedValue(apiOk([]));

    renderHookWithProvider(() => {
      useQuery({ queryKey: libraryKeys.all, queryFn: () => listGetMock() });
      return useScanProgress("lib-1");
    });

    await waitFor(() => expect(listGetMock).toHaveBeenCalledTimes(1));

    act(() => {
      FakeEventSource.instances[0].emit("probe.batch_progress", {
        library_id: "lib-1",
        done: 1000,
        total: 1000,
        failed: 0,
        run_complete: false,
      });
    });
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(listGetMock).toHaveBeenCalledTimes(1);

    act(() => {
      FakeEventSource.instances[0].emit("probe.batch_progress", {
        library_id: "lib-1",
        done: 1000,
        total: 1000,
        failed: 0,
        run_complete: true,
      });
    });
    await waitFor(() => expect(listGetMock).toHaveBeenCalledTimes(2));
  });

  it("refreshes the browse grid of the scanned library on a terminal event", async () => {
    const browseMock = mocks("browse.list.post");
    browseMock.mockReset();
    browseMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 24 }));

    renderHookWithProvider(() => {
      // The library grid reads a browse query, not the legacy library key —
      // the query a finished scan must refresh.
      useQuery({
        queryKey: browseKeys.entries("library", "lib-1", "added_desc", {}),
        queryFn: () => browseMock(),
      });
      return useScanProgress("lib-1");
    });

    await waitFor(() => expect(browseMock).toHaveBeenCalledTimes(1));

    act(() => {
      FakeEventSource.instances[0].emit("scan.completed", {
        library_id: "lib-1",
        files_found: 3,
      });
    });

    await waitFor(() => expect(browseMock).toHaveBeenCalledTimes(2));
  });

  it("refreshes the home feed on scan completion and terminal enrichment", async () => {
    const homeMock = mocks("home.list.get");
    homeMock.mockReset();
    homeMock.mockResolvedValue(apiOk({
      libraries: [],
      featured: [],
      continue_watching: [],
      favorites: [],
      recently_added: [],
    }));

    renderHookWithProvider(() => {
      useQuery({ queryKey: homeKeys.feed, queryFn: () => homeMock() });
      return useScanProgress("lib-1");
    });
    await waitFor(() => expect(homeMock).toHaveBeenCalledTimes(1));

    act(() => {
      FakeEventSource.instances[0].emit("scan.completed", { library_id: "lib-1" });
    });
    await waitFor(() => expect(homeMock).toHaveBeenCalledTimes(2));

    act(() => {
      FakeEventSource.instances[0].emit("enrichment.progress", {
        library_id: "lib-1",
        done: 3,
        total: 3,
        failed: 0,
        run_complete: true,
      });
    });
    await waitFor(() => expect(homeMock).toHaveBeenCalledTimes(3));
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

  it("loadScanProgress returns undefined for valid JSON with the wrong shape", () => {
    // A valid-JSON-wrong-shape payload must be rejected before the cast.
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

  it("isBackgroundProcessing returns false when all pools complete with terminal markers — triggers localStorage cleanup", () => {
    const fullyDone = {
      phase: "complete" as const,
      enrichDone: 17,
      enrichTotal: 17,
      enrichRunComplete: true,
      probeDone: 15,
      probeTotal: 15,
      probeRunComplete: true,
    };
    expect(isBackgroundProcessing(fullyDone)).toBe(false);
  });

  it("scanReducer stays active on done===total and finishes only on terminal markers", () => {
    let state = scanReducer(INITIAL_SCAN_STATE, { event: "scan.started" });
    state = scanReducer(state, {
      event: "scan.completed",
      scan: { files_inserted: 17, issues: [] },
    });
    state = scanReducer(state, {
      event: "enrichment.progress",
      done: 17,
      total: 17,
      failed: 2,
    });
    state = scanReducer(state, {
      event: "probe.batch_progress",
      done: 15,
      total: 15,
    });

    expect(state.phase).toBe("complete");
    expect(isBackgroundProcessing(state)).toBe(true);

    state = scanReducer(state, {
      event: "enrichment.progress",
      done: 17,
      total: 17,
      failed: 2,
      run_complete: true,
    });
    expect(isBackgroundProcessing(state)).toBe(true);

    state = scanReducer(state, {
      event: "probe.batch_progress",
      done: 15,
      total: 15,
      run_complete: true,
    });
    expect(isBackgroundProcessing(state)).toBe(false);
  });

  it("isBackgroundProcessing returns false when only enrichment runs (no probe configured)", () => {
    // User disabled probe in config — only the enrichment pool spawned.
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichDone: 13,
        enrichTotal: 17,
        probeTotal: 0,
      }),
    ).toBe(true);

    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichDone: 17,
        enrichTotal: 17,
        enrichRunComplete: true,
        probeTotal: 0,
      }),
    ).toBe(false);
  });

  it("isBackgroundProcessing returns false when probe runs but finished with no outstanding items", () => {
    // Probe finished with all already_fresh: only the terminal marker ends it.
    expect(
      isBackgroundProcessing({
        phase: "complete",
        enrichDone: 17,
        enrichTotal: 17,
        enrichRunComplete: true,
        probeDone: 17,
        probeTotal: 17,
        probeRunComplete: true,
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

      // Leading-edge write from the first event; follow-ups in the window are staged.
      expect(setItemSpy).toHaveBeenCalledTimes(1);

      act(() => {
        vi.advanceTimersByTime(2_000);
      });
      // Trailing flush wrote the latest staged state (filesFound 2, not the
      // stale leading write).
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
      // Leading write from scan.started; walk_progress is staged behind a timer.
      expect(setItemSpy).toHaveBeenCalledTimes(1);
      expect(JSON.parse(FakeLocalStorage.getItem("mariner:scan:lib-1")!).filesFound).toBeUndefined();

      unmount();

      expect(setItemSpy).toHaveBeenCalledTimes(2);
      expect(JSON.parse(FakeLocalStorage.getItem("mariner:scan:lib-1")!).filesFound).toBe(7);
    } finally {
      setItemSpy.mockRestore();
    }
  });
});
