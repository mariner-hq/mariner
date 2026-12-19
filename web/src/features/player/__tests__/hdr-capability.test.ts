import { afterEach, describe, expect, it, vi } from "vitest";
import { clientSupportsHdr } from "@/features/player/lib/hdr-capability";

function mockDisplay(hdr: boolean) {
  window.matchMedia = vi.fn((query: string) => ({
    matches: hdr && query === "(dynamic-range: high)",
    media: query,
    onchange: null,
    addListener: vi.fn(),
    removeListener: vi.fn(),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    dispatchEvent: vi.fn(),
  }));
}

describe("clientSupportsHdr", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("returns false when the display reports no HDR", () => {
    mockDisplay(false);
    expect(clientSupportsHdr("hevc")).toBe(false);
  });

  it("returns false for unknown or missing codecs", () => {
    mockDisplay(true);
    expect(clientSupportsHdr(null)).toBe(false);
    expect(clientSupportsHdr("h264")).toBe(false);
  });

  it("requires a decode probe for the advertised 10-bit codec", () => {
    mockDisplay(true);
    const canPlay = vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("");
    expect(clientSupportsHdr("hevc")).toBe(false);
    canPlay.mockReturnValue("probably");
    expect(clientSupportsHdr("hevc")).toBe(true);
    expect(canPlay).toHaveBeenCalledWith('video/mp4; codecs="hvc1.2.4.L153.B0"');
  });

  it("treats a thrown probe as unsupported", () => {
    mockDisplay(true);
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockImplementation(() => {
      throw new Error("bad codec string");
    });
    expect(clientSupportsHdr("av1")).toBe(false);
  });
});
