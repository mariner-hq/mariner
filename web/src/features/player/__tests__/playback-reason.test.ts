import { describe, expect, it } from "vitest";
import type { PlaybackReason } from "@/features/player/lib/direct-play";
import { playbackModeLabel, playbackReasonText } from "@/features/player/lib/playback-reason";
import { strings } from "@/lib/strings";

const REASONS: PlaybackReason[] = [
  "direct_supported",
  "remux_container",
  "high_bit_depth",
  "codec_unsupported",
  "container_unsupported",
  "probe_unavailable",
  "party_session",
  "playback_error",
];

describe("playbackReasonText", () => {
  it("maps every reason in the union to non-empty copy", () => {
    for (const reason of REASONS) {
      expect(playbackReasonText(reason)).toBeTruthy();
    }
  });

  it("maps each mode to its label", () => {
    expect(playbackModeLabel("direct")).toBe(strings.player.playbackDirect);
    expect(playbackModeLabel("remux")).toBe(strings.player.playbackRemux);
    expect(playbackModeLabel("hls")).toBe(strings.player.playbackTranscode);
  });
});
