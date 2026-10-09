import type { PlaybackMode, PlaybackReason } from "@/features/player/lib/direct-play";
import { strings } from "@/lib/strings";

/** Plain-language label for a decided playback mode. */
export function playbackModeLabel(mode: Exclude<PlaybackMode, null>): string {
  switch (mode) {
    case "direct":
      return strings.player.playbackDirect;
    case "remux":
      return strings.player.playbackRemux;
    case "hls":
      return strings.player.playbackTranscode;
  }
}

/** The one-line "why" for the current item's playback decision. */
export function playbackReasonText(reason: PlaybackReason): string {
  switch (reason) {
    case "direct_supported":
      return strings.player.reasonDirectSupported;
    case "remux_container":
      return strings.player.reasonRemuxContainer;
    case "high_bit_depth":
      return strings.player.reasonHighBitDepth;
    case "codec_unsupported":
      return strings.player.reasonCodecUnsupported;
    case "container_unsupported":
      return strings.player.reasonContainerUnsupported;
    case "probe_unavailable":
      return strings.player.reasonProbeUnavailable;
    case "party_session":
      return strings.player.reasonPartySession;
    case "playback_error":
      return strings.player.reasonPlaybackError;
  }
}
