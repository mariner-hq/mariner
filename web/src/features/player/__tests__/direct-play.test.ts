import { describe, expect, it, vi } from "vitest";

import {
  canDirectPlay,
  canRemuxPlay,
  directPlayMime,
  explainPlaybackMode,
  remuxableCodecs,
  remuxStreamUrl,
} from "@/features/player/lib/direct-play";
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

describe("remux (Direct Stream, WI-5)", () => {
  it("remuxableCodecs accepts the server's remuxable pairs", () => {
    for (const [video, audio] of [
      ["h264", "aac"],
      ["h264", "mp3"],
      ["hevc", "aac"],
      ["av1", "opus"],
      ["vp9", "opus"],
    ]) {
      expect(
        remuxableCodecs(summary({ container: "matroska,webm", video_codec: video, audio_codec: audio })),
      ).toBe(true);
    }
  });

  it("remuxableCodecs rejects non-remuxable pairs and missing codecs", () => {
    expect(
      remuxableCodecs(summary({ container: "matroska,webm", video_codec: "mpeg4", audio_codec: "mp3" })),
    ).toBe(false);
    expect(
      remuxableCodecs(summary({ container: "matroska,webm", video_codec: "h264", audio_codec: "dts" })),
    ).toBe(false);
    expect(
      remuxableCodecs(summary({ container: "matroska,webm", video_codec: null, audio_codec: null })),
    ).toBe(false);
    expect(remuxableCodecs(null)).toBe(false);
  });

  it("remuxableCodecs rejects mp4/mov containers even with remuxable codecs (M3)", () => {
    // The server's can_remux rejects sources whose container includes mp4/mov
    // (direct play owns them) — the client must mirror that, or it picks
    // "remux" for a server that answers with a transcode fallback.
    expect(remuxableCodecs(summary({ container: "mp4" }))).toBe(false);
    expect(remuxableCodecs(summary({ container: "mov,mp4,m4a,3gp" }))).toBe(false);
    expect(remuxableCodecs(summary({ container: "mov" }))).toBe(false);
  });

  it("remuxableCodecs accepts video-only sources (L5)", () => {
    // The server's remuxable_pair allows (video, None) — a video-only mkv
    // must take the CPU-free remux path, not HLS.
    expect(
      remuxableCodecs(summary({ container: "matroska,webm", video_codec: "h264", audio_codec: null })),
    ).toBe(true);
    expect(
      remuxableCodecs(summary({ container: "avi", video_codec: "hevc", audio_codec: null })),
    ).toBe(true);
  });

  it("canRemuxPlay probes the mp4 container with the source codecs", () => {
    const canPlayType = vi.fn<(probe: string) => CanPlayResult>(() => "");
    const video = videoWith(canPlayType);
    const src = summary({ container: "matroska,webm" });
    expect(canRemuxPlay(video, src)).toBe(false);
    // The probe targets video/mp4 — the source container is irrelevant.
    expect(canPlayType).toHaveBeenNthCalledWith(1, 'video/mp4; codecs="avc1.64001F, mp4a.40.2"');
    expect(canPlayType).toHaveBeenNthCalledWith(2, 'video/mp4; codecs="h264, aac"');
  });

  it("canRemuxPlay is true when the engine accepts the mp4 codecs", () => {
    const video = videoWith((probe) => (probe.includes("avc1.64001F") ? "probably" : ""));
    expect(canRemuxPlay(video, summary({ container: "matroska,webm" }))).toBe(true);
  });

  it("remuxStreamUrl carries the container + probed codecs", () => {
    const url = remuxStreamUrl("item-1", summary({ container: "matroska,webm", video_codec: "hevc", audio_codec: "aac" }));
    expect(url).toBe("/api/v1/items/item-1/stream?container=mp4&video_codec=hevc&audio_codec=aac");
  });

  it("remuxStreamUrl omits start_seconds for a full play", () => {
    const url = remuxStreamUrl("item-1", summary(), 0);
    expect(url).not.toContain("start_seconds");
  });

  it("remuxStreamUrl carries the anchor for a resume/far-seek (WI-5 v2)", () => {
    const url = remuxStreamUrl("item-1", summary({ container: "matroska,webm", video_codec: "hevc", audio_codec: "aac" }), 754.5);
    expect(url).toBe("/api/v1/items/item-1/stream?container=mp4&video_codec=hevc&audio_codec=aac&start_seconds=754.5");
  });
});

describe("playback mode decision", () => {
  const modeOf = (video: HTMLVideoElement, summary: TechnicalSummary) =>
    explainPlaybackMode(video, summary).mode;

  it("prefers direct play when the source is playable", () => {
    const video = videoWith((probe) => (probe.includes("avc1.64001F") ? "probably" : ""));
    expect(modeOf(video, summary())).toBe("direct");
  });

  it("routes >8-bit sources to HLS even when the browser claims to play them (10-bit AV1 black screen)", () => {
    // Doctor Strange (NAS test drive 2026-08-30): 10-bit AV1 + opus in
    // matroska — the browser's canPlayType says "maybe" for video/x-matroska
    // and direct play renders BLACK video with working audio. The HLS
    // transcode (8-bit H.264 output) always works, so >8-bit sources must
    // never direct-play or remux.
    const video = videoWith(() => "probably");
    const tenBit = summary({ container: "matroska,webm", video_codec: "av1", audio_codec: "opus", video_pix_fmt: "yuv420p10le" });
    expect(modeOf(video, tenBit)).toBe("hls");
    // p010 (VAAPI decode path) and 12-bit formats gate too.
    expect(modeOf(video, summary({ ...tenBit, video_pix_fmt: "p010" }))).toBe("hls");
    expect(modeOf(video, summary({ ...tenBit, video_pix_fmt: "yuv420p12le" }))).toBe("hls");
    // 8-bit AV1 stays direct — Land of Fear plays fine (same container, 8-bit).
    expect(modeOf(video, summary({ ...tenBit, video_pix_fmt: "yuv420p" }))).toBe("direct");
  });

  it("falls to remux when the container is not playable but the codecs are", () => {
    // Accept video/mp4 but reject video/x-matroska.
    const video = videoWith((probe) => (probe.startsWith("video/mp4") ? "maybe" : ""));
    expect(modeOf(video, summary({ container: "matroska,webm" }))).toBe("remux");
  });

  it("falls to HLS when neither direct nor remux is playable", () => {
    const video = videoWith(() => "");
    expect(modeOf(video, summary({ container: "matroska,webm" }))).toBe("hls");
    // Non-remuxable codecs (mpeg4) skip remux entirely.
    expect(
      modeOf(video, summary({ container: "avi", video_codec: "mpeg4", audio_codec: "mp3" })),
    ).toBe("hls");
  });
});

describe("explainPlaybackMode (MAR-050 reasons)", () => {
  it("explains direct play as device-supported", () => {
    const video = videoWith((probe) => (probe.includes("avc1.64001F") ? "probably" : ""));
    expect(explainPlaybackMode(video, summary())).toEqual({
      mode: "direct",
      reason: "direct_supported",
    });
  });

  it("explains remux as a container gap", () => {
    const video = videoWith((probe) => (probe.startsWith("video/mp4") ? "maybe" : ""));
    expect(explainPlaybackMode(video, summary({ container: "matroska,webm" }))).toEqual({
      mode: "remux",
      reason: "remux_container",
    });
  });

  it("explains high bit depth ahead of the codec checks", () => {
    const video = videoWith(() => "probably");
    expect(
      explainPlaybackMode(video, summary({ video_pix_fmt: "yuv420p10le" })),
    ).toEqual({ mode: "hls", reason: "high_bit_depth" });
  });

  it("distinguishes an unrecognised container from an unsupported codec", () => {
    const video = videoWith(() => "");
    // A container the player can neither play nor remux is a container gap.
    expect(explainPlaybackMode(video, summary({ container: "ogg" }))).toEqual({
      mode: "hls",
      reason: "container_unsupported",
    });
    // A remuxable container the browser still refuses is a codec gap — even
    // one (flv) with no native MIME mapping.
    expect(explainPlaybackMode(video, summary({ container: "matroska,webm" }))).toEqual({
      mode: "hls",
      reason: "codec_unsupported",
    });
    expect(explainPlaybackMode(video, summary({ container: "flv" }))).toEqual({
      mode: "hls",
      reason: "codec_unsupported",
    });
  });
});
