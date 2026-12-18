import { describe, expect, it } from "vitest";
import { hlsRemintTarget, isEvictedFragmentError } from "@/features/player/lib/hls-remint";

describe("evicted HLS fragment detection", () => {
  it("matches a fatal network 404 on a fragment and ignores other errors", () => {
    expect(
      isEvictedFragmentError({
        fatal: true,
        type: "networkError",
        response: { code: 404 },
        frag: { start: 12 },
      }),
    ).toBe(true);
    expect(
      isEvictedFragmentError({
        fatal: true,
        type: "networkError",
        response: { code: 500 },
        frag: { start: 12 },
      }),
    ).toBe(false);
    expect(
      isEvictedFragmentError({
        fatal: false,
        type: "networkError",
        response: { code: 404 },
        frag: { start: 12 },
      }),
    ).toBe(false);
    expect(
      isEvictedFragmentError({
        fatal: true,
        type: "networkError",
        response: { code: 404 },
      }),
    ).toBe(false);
  });

  it("rebases the fragment's media start onto the session's content anchor", () => {
    expect(hlsRemintTarget(600, 12)).toBe(612);
    expect(hlsRemintTarget(0, 0)).toBe(0);
    expect(hlsRemintTarget(10, -20)).toBe(0);
  });
});
