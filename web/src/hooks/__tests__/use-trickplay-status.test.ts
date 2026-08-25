import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { useTrickplayStatus } from "@/hooks/use-trickplay-status";
import type { components } from "@/types/api";

type TrickplayStatusResponse = components["schemas"]["TrickplayStatusResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const statusMock = mocks("libraries.trickplay_status.get");

const STATUS: TrickplayStatusResponse = {
  queue_depth: 2,
  total_processed: 10,
  generated: 7,
  already_fresh: 2,
  failed: 1,
  recent_failures: [],
};

beforeEach(() => {
  statusMock.mockReset();
});

describe("use-trickplay-status hook", () => {
  it("loads the trickplay worker-pool status for the library", async () => {
    statusMock.mockResolvedValue(apiOk(STATUS));

    const { result } = renderHookWithProvider(() => useTrickplayStatus("lib-1"));
    expect(result.current.isPending).toBe(true);

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(STATUS);
    expect(statusMock).toHaveBeenCalledWith("lib-1");
  });

  it("does not fetch while the library id is empty", () => {
    const { result } = renderHookWithProvider(() => useTrickplayStatus(""));

    expect(result.current.isPending).toBe(true);
    expect(statusMock).not.toHaveBeenCalled();
  });

  it("surfaces an API error (e.g. trickplay not configured) with no data", async () => {
    statusMock.mockRejectedValue({ code: "service_unavailable", message: "trickplay not configured" });

    const { result } = renderHookWithProvider(() => useTrickplayStatus("lib-1"));
    await vi.waitFor(() => expect(result.current.isError).toBe(true));

    expect(result.current.data).toBeUndefined();
  });

  it("does not poll while the library is idle (interval gate returns false)", async () => {
    vi.useFakeTimers();
    try {
      statusMock.mockResolvedValue(apiOk({ ...STATUS, queue_depth: 0 }));

      const { result } = renderHookWithProvider(() => useTrickplayStatus("lib-1", false));
      await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
      expect(statusMock).toHaveBeenCalledTimes(1);

      // No run active and the queue is drained — the gate returns false, so
      // the 10s interval never fires.
      await vi.advanceTimersByTimeAsync(20_000);
      expect(statusMock).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("polls while the run is active and stops once it drains", async () => {
    vi.useFakeTimers();
    try {
      statusMock.mockResolvedValue(apiOk({ ...STATUS, queue_depth: 2 }));

      const { result, rerender } = renderHookWithProvider(
        (props: { active: boolean }) => useTrickplayStatus("lib-1", props.active),
        { active: true },
      );
      await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
      expect(statusMock).toHaveBeenCalledTimes(1);

      // Active run → the interval keeps polling.
      await vi.advanceTimersByTimeAsync(10_000);
      expect(statusMock).toHaveBeenCalledTimes(2);

      // Run ends (probe/enrichment done) but the queue is still draining →
      // queue_depth keeps the poll alive until the pool empties.
      rerender({ active: false });
      await vi.advanceTimersByTimeAsync(10_000);
      expect(statusMock).toHaveBeenCalledTimes(3);

      // Queue drained → the gate returns false → polling stops.
      statusMock.mockResolvedValue(apiOk({ ...STATUS, queue_depth: 0 }));
      await vi.advanceTimersByTimeAsync(20_000);
      expect(statusMock).toHaveBeenCalledTimes(4);
      await vi.advanceTimersByTimeAsync(20_000);
      expect(statusMock).toHaveBeenCalledTimes(4);
    } finally {
      vi.useRealTimers();
    }
  });
});
