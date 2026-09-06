import { describe, expect, it } from "vitest";
import { sessionWindowStart } from "@/features/player/lib/player-utils";

describe("sessionWindowStart", () => {
  it("is 0 for direct play — the element seeks natively, media time IS content time", () => {
    expect(sessionWindowStart("direct", 754, 754)).toBe(0);
    expect(sessionWindowStart("direct", 754, undefined)).toBe(0);
  });

  it("anchors remux at the REQUESTED start — its stream URL carries the exact anchor", () => {
    expect(sessionWindowStart("remux", 754, undefined)).toBe(754);
    expect(sessionWindowStart("remux", 0, undefined)).toBe(0);
  });

  it("anchors HLS at the minted session's EFFECTIVE start when the server reports one", () => {
    // Near-end skip-credits request: the client asks for 2_570, the server
    // backs the anchor off to 2_560 (real video end − runway). The counter
    // must map off 2_560 or it would run past the true end of the window.
    expect(sessionWindowStart("hls", 2_570, 2_560)).toBe(2_560);
  });

  it("falls back to the requested start while the HLS session is still minting", () => {
    expect(sessionWindowStart("hls", 754, undefined)).toBe(754);
    expect(sessionWindowStart("hls", 0, undefined)).toBe(0);
    expect(sessionWindowStart("hls", 754, 754)).toBe(754);
  });

  it("treats a null requested start as 0 before the resume decision", () => {
    expect(sessionWindowStart("hls", null, undefined)).toBe(0);
    expect(sessionWindowStart("remux", null, undefined)).toBe(0);
    expect(sessionWindowStart(null, null, undefined)).toBe(0);
    expect(sessionWindowStart("direct", null, undefined)).toBe(0);
  });

  it("never lets a reported anchor override a non-HLS mode", () => {
    // Remux has no minted session — a stale HLS response must not leak in.
    const staleSessionStart = 2_560 as number | undefined;
    expect(sessionWindowStart("remux", 754, staleSessionStart)).toBe(754);
  });
});
