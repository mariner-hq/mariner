import { describe, expect, it, vi } from "vitest";

import { canDirectPlay, directPlayMime } from "@/features/player/lib/direct-play";
import type { components } from "@/types/api";

type TechnicalSummary = components["schemas"]["TechnicalSummaryResponse"];

function summary(overrides: Partial<TechnicalSummary> = {}): TechnicalSummary {
  return { container: "mp4", video_codec: "h264", audio_codec: "aac", ...overrides } as TechnicalSummary;
}

type CanPlayResult = "" | "maybe" | "probably";

function videoWith(canPlayType: (probe: string) => CanPlayResult): HTMLVideoElement {
  const video = document.createElement("video");
  vi.spyOn(video, "canPlayType").mockImplementation(canPlayType);
  return video;
}

describe("directPlayMime", () => {
  it("maps a container to its MIME base", () => {
    expect(directPlayMime(summary({ container: "mp4" }))).toBe("video/mp4");
  });

  it("accepts the first known alias from a comma-joined ffprobe format list", () => {
    expect(directPlayMime(summary({ container: "matroska,mkv" }))).toBe("video/x-matroska");
    expect(directPlayMime(summary({ container: "avi,mov" }))).toBe("video/x-msvideo");
  });

  it("returns null for an unknown or missing container", () => {
    expect(directPlayMime(summary({ container: "flv" }))).toBeNull();
    expect(directPlayMime(null)).toBeNull();
    expect(directPlayMime(summary({ container: null }))).toBeNull();
  });
});

describe("canDirectPlay", () => {
  it("is false without a video element or a playable container", () => {
    const video = videoWith(() => "maybe");
    expect(canDirectPlay(null, summary())).toBe(false);
    expect(canDirectPlay(video, null)).toBe(false);
    expect(canDirectPlay(video, summary({ container: "flv" }))).toBe(false);
  });

  it("probes RFC 6381 codec hints first, then the raw names", () => {
    const canPlayType = vi.fn<(probe: string) => CanPlayResult>(() => "");
    const video = videoWith(canPlayType);
    expect(canDirectPlay(video, summary())).toBe(false);
    expect(canPlayType).toHaveBeenNthCalledWith(1, 'video/mp4; codecs="avc1.64001F, mp4a.40.2"');
    expect(canPlayType).toHaveBeenNthCalledWith(2, 'video/mp4; codecs="h264, aac"');
  });

  it("is true when any probe is accepted", () => {
    const video = videoWith((probe) => (probe.includes("avc1.64001F") ? "probably" : ""));
    expect(canDirectPlay(video, summary())).toBe(true);
  });

  it("probes the bare MIME when no codecs are known", () => {
    const canPlayType = vi.fn<(probe: string) => CanPlayResult>(() => "");
    const video = videoWith(canPlayType);
    expect(canDirectPlay(video, summary({ video_codec: null, audio_codec: null }))).toBe(false);
    expect(canPlayType).toHaveBeenCalledTimes(1);
    expect(canPlayType).toHaveBeenCalledWith("video/mp4");
  });

  it("returns false when canPlayType throws", () => {
    const video = videoWith(() => {
      throw new Error("probe denied");
    });
    expect(canDirectPlay(video, summary())).toBe(false);
  });
});
