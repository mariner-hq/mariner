import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import {
  INITIAL_SCAN_STATE,
  aggregateScanProgress,
  isScanMeasurementComplete,
  scanReducer,
  useStartScan,
} from "@/hooks/use-scan";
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
  it("starts at idle and follows the pipeline phases", () => {
    const started = scanReducer(INITIAL_SCAN_STATE, { event: "scan.started" });
    expect(started.phase).toBe("walk");

    const walking = scanReducer(started, { event: "scan.walk_progress", files_found: 150 });
    expect(walking.phase).toBe("walk");
    expect(walking.filesFound).toBe(150);

    const probing = scanReducer(walking, { event: "probe.batch_progress", done: 5, total: 10 });
    expect(probing.phase).toBe("probe");
    expect(probing.probeDone).toBe(5);
    expect(probing.probeTotal).toBe(10);

    const enriching = scanReducer(probing, { event: "enrichment.progress", done: 3, total: 10, failed: 1 });
    expect(enriching.phase).toBe("enrich");
    expect(enriching.enrichDone).toBe(3);
    expect(enriching.enrichTotal).toBe(10);
    expect(enriching.enrichFailed).toBe(1);

    const done = scanReducer(enriching, {
      event: "scan.completed",
      duration_secs: 9,
      scan: { issues: [{ path: "/a.mkv", message: "unreadable" }], files_inserted: 120 },
      enrichment: { items_enriched: 118, items_failed: 2 },
    });
    expect(done.phase).toBe("complete");
    expect(done.durationSecs).toBe(9);
    expect(done.issues).toBe(1);
    expect(done.enrichmentFailures).toBe(2);
    expect(done.itemsAdded).toBe(120);
    expect(done.itemsEnriched).toBe(118);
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
    const state = scanReducer(INITIAL_SCAN_STATE, {
      event: "trickplay.batch_progress",
      done: 8,
      total: 17,
      generated: 6,
      already_fresh: 2,
      failed: 1,
    });
    expect(state.phase).toBe("idle"); // batch_progress doesn't change phase
    expect(state.trickplayDone).toBe(8);
    expect(state.trickplayTotal).toBe(17);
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
    expect(state.trickplayDone).toBe(17); // capped, not 18
  });

  it("never regresses trickplayTotal — uses max of queued, previous, and batch total", () => {
    const afterScan = scanReducer(INITIAL_SCAN_STATE, {
      event: "scan.completed",
      scan: { issues: [] },
      trickplay_enqueued: 17,
    });
    expect(afterScan.trickplayQueued).toBe(17);

    // First batch_progress: total = 17 (10 processed + 7 pending).
    const first = scanReducer(afterScan, {
      event: "trickplay.batch_progress",
      done: 10,
      total: 17,
    });
    expect(first.trickplayTotal).toBe(17);

    // Second batch_progress: total shrinks to 14 because 3 already-fresh
    // items drained pending faster than total_processed rose.
    const second = scanReducer(first, {
      event: "trickplay.batch_progress",
      done: 12,
      total: 14,
    });
    // Must NOT regress — anchored to the max of queued and previous total.
    expect(second.trickplayTotal).toBe(17);
  });

  it("caps generated done at queued total, not batch_progress total", () => {
    const state = scanReducer(
      { phase: "complete", trickplayQueued: 17, trickplayDone: 16, trickplayTotal: 17 },
      { event: "trickplay.generated" },
    );
    expect(state.trickplayDone).toBe(17);
    // Should not exceed 17 even without a batch_progress total.
    const over = scanReducer(state, { event: "trickplay.generated" });
    expect(over.trickplayDone).toBe(17);
  });

  it("handles a pipeline without enrichment (no providers configured)", () => {
    const started = scanReducer(INITIAL_SCAN_STATE, { event: "scan.started" });
    const done = scanReducer(started, {
      event: "scan.completed",
      duration_secs: 2,
      scan: { issues: [] },
    });
    expect(done.phase).toBe("complete");
    expect(done.issues).toBe(0);
    expect(done.enrichmentFailures).toBeUndefined();
    expect(done.itemsAdded).toBeUndefined();
  });
});

describe("aggregateScanProgress", () => {
  it("returns idle for no libraries", () => {
    expect(aggregateScanProgress([])).toEqual({ ...INITIAL_SCAN_STATE });
  });

  it("takes the furthest phase and sums the walk counters", () => {
    const state = aggregateScanProgress([
      { phase: "walk", filesFound: 100 },
      { phase: "probe", probeDone: 10, probeTotal: 20 },
    ]);
    expect(state.phase).toBe("probe");
    expect(state.filesFound).toBe(100);
    expect(state.probeDone).toBe(10);
    expect(state.probeTotal).toBe(20);
  });

  it("renders complete-plus-running as finishing (almost done)", () => {
    const state = aggregateScanProgress([
      { phase: "complete", itemsAdded: 100, issues: 1 },
      { phase: "walk", filesFound: 42 },
    ]);
    expect(state.phase).toBe("finishing");
    expect(state.itemsAdded).toBe(100);
    expect(state.filesFound).toBe(42);
    expect(state.issues).toBe(1);
  });

  it("is complete only when every library is complete, summing the reports", () => {
    const state = aggregateScanProgress([
      { phase: "complete", itemsAdded: 100, issues: 1, enrichmentFailures: 2 },
      { phase: "complete", itemsAdded: 42, issues: 3 },
    ]);
    expect(state.phase).toBe("complete");
    expect(state.itemsAdded).toBe(142);
    expect(state.issues).toBe(4);
    expect(state.enrichmentFailures).toBe(2);
  });

  it("sums enrichment counters across libraries", () => {
    const state = aggregateScanProgress([
      { phase: "enrich", enrichDone: 20, enrichTotal: 100, enrichFailed: 1 },
      { phase: "enrich", enrichDone: 5, enrichTotal: 20 },
    ]);
    expect(state.phase).toBe("enrich");
    expect(state.enrichDone).toBe(25);
    expect(state.enrichTotal).toBe(120);
    expect(state.enrichFailed).toBe(1);
  });

  it("sums trickplay counters across libraries", () => {
    const state = aggregateScanProgress([
      { phase: "complete", trickplayQueued: 17, trickplayDone: 12, trickplayTotal: 17, trickplayFailed: 1 },
      { phase: "complete", trickplayQueued: 8, trickplayDone: 8, trickplayTotal: 8 },
    ]);
    expect(state.phase).toBe("complete");
    expect(state.trickplayQueued).toBe(25);
    expect(state.trickplayDone).toBe(20);
    expect(state.trickplayTotal).toBe(25);
    expect(state.trickplayFailed).toBe(1);
  });
});

describe("isScanMeasurementComplete", () => {
  it("is false before a measured phase or after completion", () => {
    expect(isScanMeasurementComplete({ phase: "idle" })).toBe(false);
    expect(isScanMeasurementComplete({ phase: "walk" })).toBe(false);
    expect(isScanMeasurementComplete({ phase: "complete" })).toBe(false);
  });

  it("is true only once the probe batch fully drains", () => {
    expect(isScanMeasurementComplete({ phase: "probe", probeDone: 100, probeTotal: 100 })).toBe(true);
    expect(isScanMeasurementComplete({ phase: "probe", probeDone: 99, probeTotal: 100 })).toBe(false);
  });

  it("is true once enrichment fully drains", () => {
    expect(isScanMeasurementComplete({ phase: "enrich", enrichDone: 17, enrichTotal: 17 })).toBe(true);
    expect(isScanMeasurementComplete({ phase: "enrich", enrichDone: 16, enrichTotal: 17 })).toBe(false);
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
