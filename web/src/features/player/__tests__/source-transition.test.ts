import { expect, it, vi } from "vitest";
import { SourceTransition } from "@/features/player/lib/source-transition";

it("ignores superseded readiness and restores the working source at the latest paused target once", () => {
  const source = new SourceTransition();
  const restore = vi.fn();
  source.begin("hls", 85, true, restore);
  const stale = source.hlsAttachment(80);
  expect(stale.offset).toBe(5);
  source.begin("hls", 85, true, vi.fn());
  expect(stale.ready()).toBeNull();
  expect(source.togglePending("hls")).toBe(false);
  expect(source.retarget("hls", 95)).toBe(true);
  expect(source.rollback()).toBe(true);
  expect(restore).toHaveBeenCalledWith(95, false);
  expect(source.rollback()).toBe(false);
});

it("retires rollback on readiness or cancellation and consumes native autoplay once", () => {
  const source = new SourceTransition();
  source.begin("direct", 22, true, vi.fn());
  expect(source.nativeReady()).toEqual({ seek: 22, play: true });
  expect(source.nativeReady()).toEqual({ seek: null, play: false });
  expect(source.rollback()).toBe(false);
  source.begin("hls", 22, false, vi.fn());
  const previous = source.hlsAttachment(22);
  source.cancel();
  expect(previous.ready()).toBeNull();
  expect(source.rollback()).toBe(false);
  expect(source.position).toBeNull();
});
