import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useRemuxFinalizePoll } from "@/features/player/hooks/use-remux-finalize";

/** The hook polls HEAD on the remux URL; `fetch` is stubbed to serve headers
 *  from this mutable map so each test controls the growing→finalized flip. */
function headResponse(headers: Record<string, string>): Response {
  return new Response(null, { status: 200, headers });
}

describe("useRemuxFinalizePoll (WI-5 v2)", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  function setup(headers: Record<string, string>) {
    const fetchMock = vi.fn(async (_url: string, _init?: RequestInit) => headResponse(headers));
    vi.stubGlobal("fetch", fetchMock);
    const onFinalize = vi.fn();
    const view = renderHook(() =>
      useRemuxFinalizePoll({
        active: true,
        itemId: "item-1",
        summary: { container: "matroska,webm", video_codec: "h264", audio_codec: "aac" } as never,
        startSeconds: 754,
        onFinalize,
      }),
    );
    return { view, fetchMock, onFinalize, headers };
  }

  it("fires onFinalize with wasGrowing=true on the growing → finalized transition", async () => {
    const { fetchMock, onFinalize, headers } = setup({ "accept-ranges": "none" });

    // First poll (after half the interval) sees the growing state.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_000);
    });
    expect(onFinalize).not.toHaveBeenCalled();
    expect(fetchMock).toHaveBeenCalledTimes(1);

    // Keep polling while growing.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_000);
    });
    expect(fetchMock).toHaveBeenCalledTimes(2);

    // The job finishes — the next HEAD reports the finalized state.
    headers["accept-ranges"] = "bytes";
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_000);
    });
    expect(onFinalize).toHaveBeenCalledTimes(1);
    expect(onFinalize).toHaveBeenCalledWith(true);
    // Polling stops once finalized.
    const calls = fetchMock.mock.calls.length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(fetchMock.mock.calls.length).toBe(calls);
  });

  it("reports wasGrowing=false for a cache-hit play (first poll already finalized)", async () => {
    const { onFinalize, fetchMock } = setup({ "accept-ranges": "bytes" });

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_000);
    });
    // Finalized on the first poll: the provider re-enables seeking but must
    // NOT swap the src (it's already the finalized file).
    expect(onFinalize).toHaveBeenCalledTimes(1);
    expect(onFinalize).toHaveBeenCalledWith(false);

    // And polling stops (nothing to wait for).
    const calls = fetchMock.mock.calls.length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(fetchMock.mock.calls.length).toBe(calls);
  });

  it("polls the anchored URL (start_seconds included)", async () => {
    const { fetchMock } = setup({ "accept-ranges": "none" });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_000);
    });
    const url = fetchMock.mock.calls[0]?.[0];
    expect(url).toContain("start_seconds=754");
    expect(url).toContain("/api/v1/items/item-1/stream");
  });

  it("stops polling on a transcode-fallback serve-mode signal (M3)", async () => {
    // A transcode fallback under a remux request is protocol-identical to a
    // growing remux (chunked, Accept-Ranges: none) but never finalizes — the
    // poll must stop and re-enable seeking instead of running forever.
    const { fetchMock, onFinalize } = setup({
      "accept-ranges": "none",
      "x-mariner-serve-mode": "transcode",
    });

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_000);
    });
    expect(onFinalize).toHaveBeenCalledTimes(1);
    expect(onFinalize).toHaveBeenCalledWith(false); // no src swap — the transcode stream is playing

    const calls = fetchMock.mock.calls.length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(fetchMock.mock.calls.length).toBe(calls);
  });

  it("gives up after a bounded number of polls (forty-five-fc)", async () => {
    const { fetchMock, onFinalize } = setup({ "accept-ranges": "none" });

    // 90 polls at a 2 s cadence ≈ 3 min of a job that takes ~1–1.5 min.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_000 + 91 * 2_000);
    });
    expect(fetchMock.mock.calls.length).toBe(90);
    expect(onFinalize).toHaveBeenCalledTimes(1);
    expect(onFinalize).toHaveBeenCalledWith(false);
  });
});
