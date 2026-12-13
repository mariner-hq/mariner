import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useProbeTimeout } from "@/features/player/hooks/use-probe-timeout";
import { PROBE_POLL_WINDOW_MS } from "@/hooks/use-items";

describe("useProbeTimeout", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("times out a pending probe and resets for a new item or a verdict", async () => {
    const { result, rerender } = renderHook(
      ({ pending, itemId }) => useProbeTimeout(pending, itemId),
      { initialProps: { pending: true, itemId: "item-1" } },
    );

    expect(result.current).toBe(false);
    await act(async () => {
      vi.advanceTimersByTime(PROBE_POLL_WINDOW_MS - 1);
    });
    expect(result.current).toBe(false);
    await act(async () => {
      vi.advanceTimersByTime(1);
    });
    expect(result.current).toBe(true);

    rerender({ pending: true, itemId: "item-2" });
    expect(result.current).toBe(false);
    await act(async () => {
      vi.advanceTimersByTime(PROBE_POLL_WINDOW_MS);
    });
    expect(result.current).toBe(true);

    rerender({ pending: false, itemId: "item-2" });
    expect(result.current).toBe(false);
  });
});
