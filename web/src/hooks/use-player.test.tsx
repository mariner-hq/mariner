import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { usePlayer } from "@/hooks/use-player";

function wrapper({ children }: { children: ReactNode }) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
}

describe("usePlayer", () => {
  it("starts paused at position 0 with the mock episode", () => {
    const { result } = renderHook(() => usePlayer(), { wrapper });
    expect(result.current.state.playing).toBe(false);
    expect(result.current.state.position).toBe(0);
    expect(result.current.ctx.title).toBe("Example Title");
    // Idle + paused → chrome visible.
    expect(result.current.derived.showChrome).toBe(true);
  });

  it("keeps actions referentially stable across renders (memoized chrome)", () => {
    const { result, rerender } = renderHook(() => usePlayer(), { wrapper });
    const first = result.current.actions;
    rerender();
    expect(result.current.actions.togglePlay).toBe(first.togglePlay);
    expect(result.current.actions.onSeek).toBe(first.onSeek);
    expect(result.current.actions.openSettings).toBe(first.openSettings);
  });

  it("enters buffering on play, then starts the simulated clock", () => {
    vi.useFakeTimers();
    try {
      const { result } = renderHook(() => usePlayer(), { wrapper });
      act(() => result.current.actions.togglePlay());
      expect(result.current.state.buffering).toBe(true);

      act(() => {
        vi.advanceTimersByTime(1_200);
      });
      expect(result.current.state.buffering).toBe(false);
      expect(result.current.state.playing).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("only offers skip-intro when resuming before the intro ends", () => {
    const { result } = renderHook(() => usePlayer(), { wrapper });

    // Resuming mid-episode (mock resumeAt 754s, intro ends at 45s) must not
    // offer to seek back to the intro.
    act(() => result.current.actions.startPlayback(result.current.ctx.resumeAt));
    expect(result.current.state.showSkipIntro).toBe(false);

    // Starting from the beginning keeps the pill available.
    act(() => result.current.actions.startPlayback(0));
    expect(result.current.state.showSkipIntro).toBe(true);
  });
});
