import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { useMusicQueue } from "@/features/player/hooks/use-music-queue";

describe("useMusicQueue", () => {
  it("advances once when duplicate ended events come from the old track", () => {
    const open = vi.fn();
    const { result } = renderHook(() => useMusicQueue(open));

    act(() => result.current.start(["first", "second", "third"], 0, true));
    act(() => {
      expect(result.current.step(1, "first")).toBe(true);
      expect(result.current.step(1, "first")).toBe(false);
    });

    expect(open.mock.calls).toEqual([["first"], ["second"]]);
    expect(result.current.queue).toMatchObject({ index: 1, resume: false });
  });

  it("does not wrap past the last track or advance after closing", () => {
    const open = vi.fn();
    const { result } = renderHook(() => useMusicQueue(open));

    act(() => result.current.start(["only"], 0));
    act(() => {
      expect(result.current.step(-1)).toBe(false);
      expect(result.current.step(1)).toBe(false);
      result.current.clear();
      expect(result.current.step(1, "only")).toBe(false);
    });

    expect(open).toHaveBeenCalledTimes(1);
    expect(result.current.queue).toBeNull();
  });
});
