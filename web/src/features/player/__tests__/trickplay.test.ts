import { describe, expect, it } from "vitest";
import { parseTrickplayFrames, trickplayFrameAt, type TrickplayManifest } from "@/features/player/lib/trickplay";

function manifest(frames: unknown, intervalSeconds = 10, frameCount = 2): TrickplayManifest {
  return {
    sprite_url: "/api/v1/items/item-1/trickplay/sprite.jpg",
    thumb_width: 320,
    thumb_height: 180,
    tile_columns: 2,
    tile_rows: 1,
    interval_seconds: intervalSeconds,
    frame_count: frameCount,
    frames,
  };
}

describe("parseTrickplayFrames", () => {
  it("accepts well-formed frame rows", () => {
    expect(
      parseTrickplayFrames([
        { t: 0, x: 0, y: 0 },
        { t: 10, x: 320, y: 0 },
      ]),
    ).toEqual([
      { t: 0, x: 0, y: 0 },
      { t: 10, x: 320, y: 0 },
    ]);
  });

  it("drops malformed rows instead of crashing", () => {
    const frames = parseTrickplayFrames([
      { t: 0, x: 0, y: 0 },
      { t: "ten", x: 320, y: 0 },
      null,
      { t: 20, x: 0, y: 0 },
      { x: 5, y: 5 },
    ]);
    expect(frames).toEqual([
      { t: 0, x: 0, y: 0 },
      { t: 20, x: 0, y: 0 },
    ]);
  });

  it("rejects non-array payloads", () => {
    expect(parseTrickplayFrames(null)).toEqual([]);
    expect(parseTrickplayFrames({ t: 0, x: 0, y: 0 })).toEqual([]);
    expect(parseTrickplayFrames("frames")).toEqual([]);
    expect(parseTrickplayFrames(undefined)).toEqual([]);
  });

  it("rejects non-finite coordinates", () => {
    expect(parseTrickplayFrames([{ t: 0, x: Number.NaN, y: 0 }])).toEqual([]);
    expect(parseTrickplayFrames([{ t: Number.POSITIVE_INFINITY, x: 0, y: 0 }])).toEqual([]);
  });
});

describe("trickplayFrameAt", () => {
  const m = manifest(
    [
      { t: 0, x: 0, y: 0 },
      { t: 10, x: 320, y: 0 },
    ],
    10,
    2,
  );

  it("selects the frame covering the requested second", () => {
    expect(trickplayFrameAt(m, 0)).toEqual({ t: 0, x: 0, y: 0 });
    expect(trickplayFrameAt(m, 9.9)).toEqual({ t: 0, x: 0, y: 0 });
    expect(trickplayFrameAt(m, 10)).toEqual({ t: 10, x: 320, y: 0 });
  });

  it("clamps past-the-end scrubbing to the last frame", () => {
    expect(trickplayFrameAt(m, 999)).toEqual({ t: 10, x: 320, y: 0 });
  });

  it("clamps negative scrubbing to the first frame", () => {
    expect(trickplayFrameAt(m, -5)).toEqual({ t: 0, x: 0, y: 0 });
  });

  it("returns null when the manifest has no usable frames", () => {
    expect(trickplayFrameAt(manifest(null), 5)).toBeNull();
    expect(trickplayFrameAt(manifest([], 10, 0), 5)).toBeNull();
  });

  it("returns null when the interval is invalid", () => {
    expect(trickplayFrameAt(manifest([{ t: 0, x: 0, y: 0 }], 0, 1), 5)).toBeNull();
  });
});
