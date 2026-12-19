/** Conservative client-side HDR capability gate for the player's HDR/10-bit
 *  toggle. The server advertises the best available HDR output codec for the
 *  item; the client only offers the toggle when its display reports HDR
 *  capability and the browser can decode that 10-bit codec (native or MSE). */

/** RFC 6381 probe strings for the 10-bit HDR codecs the server can emit. */
const HDR_CODEC_PROBES: Record<string, string[]> = {
  hevc: [
    'video/mp4; codecs="hvc1.2.4.L153.B0"',
    'video/mp4; codecs="hev1.2.4.L153.B0"',
    'video/mp4; codecs="hvc1.2.4.L150.B0"',
  ],
  av1: ['video/mp4; codecs="av01.0.08M.10"', 'video/mp4; codecs="av01.0.04M.10"'],
};

function displaySupportsHdr(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  try {
    return (
      window.matchMedia("(dynamic-range: high)").matches ||
      window.matchMedia("(video-dynamic-range: high)").matches
    );
  } catch {
    return false;
  }
}

function canPlayProbe(probe: string): boolean {
  if (typeof document !== "undefined") {
    try {
      const video = document.createElement("video");
      if (video.canPlayType(probe) !== "") return true;
    } catch {
      // Exotic codec strings throw in some engines — treat as unsupported.
    }
  }
  if (typeof MediaSource !== "undefined" && typeof MediaSource.isTypeSupported === "function") {
    try {
      if (MediaSource.isTypeSupported(probe)) return true;
    } catch {
      // Treat an invalid probe as unsupported.
    }
  }
  return false;
}

/** Whether this browser/display can play the server's best HDR output codec.
 *  Unknown/failed checks return false and keep playback SDR. */
export function clientSupportsHdr(codec: string | null | undefined): boolean {
  if (!codec || !displaySupportsHdr()) return false;
  let probes: string[];
  switch (codec.toLowerCase()) {
    case "hevc":
      probes = HDR_CODEC_PROBES.hevc;
      break;
    case "av1":
      probes = HDR_CODEC_PROBES.av1;
      break;
    default:
      return false;
  }
  return probes.some(canPlayProbe);
}
