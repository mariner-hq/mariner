import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useChromeState } from "@/features/player/hooks/use-chrome-state";

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("useChromeState", () => {
  it("starts idle with the drawer closed, subtitles tab ready and autoplay-next on", () => {
    const { result } = renderHook(() => useChromeState());
    expect(result.current.idle).toBe(true);
    expect(result.current.settingsOpen).toBe(false);
    expect(result.current.settingsTab).toBe("quality");
    expect(result.current.nextUpVisible).toBe(false);
    expect(result.current.autoplayNext).toBe(true);
  });

  it("openSettings opens the drawer on the quality tab", () => {
    const { result } = renderHook(() => useChromeState());
    act(() => result.current.openSettings());
    expect(result.current.settingsOpen).toBe(true);
    expect(result.current.settingsTab).toBe("quality");
  });

  it("openSubtitles opens the drawer on the subtitles tab", () => {
    const { result } = renderHook(() => useChromeState());
    act(() => result.current.openSubtitles());
    expect(result.current.settingsOpen).toBe(true);
    expect(result.current.settingsTab).toBe("subtitles");
  });

  it("closeSettings closes the drawer", () => {
    const { result } = renderHook(() => useChromeState());
    act(() => result.current.openSettings());
    act(() => result.current.closeSettings());
    expect(result.current.settingsOpen).toBe(false);
  });

  it("poke reveals the chrome and idle auto-hides it again after 2.5s", async () => {
    const { result } = renderHook(() => useChromeState());
    act(() => result.current.poke());
    expect(result.current.idle).toBe(false);

    await act(async () => {
      vi.advanceTimersByTime(2_500);
    });
    expect(result.current.idle).toBe(true);
  });

  it("setAutoplayNext flips the next-up autoplay preference", () => {
    const { result } = renderHook(() => useChromeState());
    act(() => result.current.setAutoplayNext(false));
    expect(result.current.autoplayNext).toBe(false);
  });
});
