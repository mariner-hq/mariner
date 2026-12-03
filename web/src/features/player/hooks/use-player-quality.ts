import { useCallback } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";
import type HlsType from "hls.js";

import { AUTO_QUALITY_ID } from "@/features/player/hooks/use-player";
import { resolveHlsLevelIndex } from "@/features/player/lib/hls-level-resolve";
import { client } from "@/lib/client";
import { QUALITY_SWITCH_LOOKAHEAD_S, QUALITY_SWITCH_POLL_MS, QUALITY_SWITCH_WAIT_MS } from "@/features/player/lib/player-constants";

interface QualityParams {
  hlsRef: RefObject<HlsType | null>;
  /** The live HLS session (id + ladder order) — the smooth-switch wait reads
   *  the target tier's playlist URL from it. */
  hlsSessionRef: RefObject<{ sessionId: string; tiers: string[] } | null>;
  manualLevelRef: RefObject<string | null>;
  videoRef: RefObject<HTMLVideoElement | null>;
  setActiveQuality: Dispatch<SetStateAction<string>>;
}

/** Sum of a variant playlist's segment durations — how far the tier is ready,
 *  since the lazy transcode appends a segment only once fully written. Scans
 *  rather than splits: the poll runs every 500 ms. */
function playlistWindowEndSeconds(text: string): number {
  let total = 0;
  let searchFrom = 0;
  let start = text.indexOf("#EXTINF:", searchFrom);
  while (start !== -1) {
    searchFrom = start + "#EXTINF:".length;
    const comma = text.indexOf(",", searchFrom);
    const end = comma === -1 ? text.length : comma;
    const seconds = Number(text.slice(searchFrom, end));
    if (Number.isFinite(seconds)) total += seconds;
    searchFrom = end;
    start = text.indexOf("#EXTINF:", searchFrom);
  }
  return total;
}

/** Quality selection: a smooth switch waits until the target tier's segments
 *  cover the current position, so the current quality keeps playing without a
 *  buffer flush or stall; it gives up at the deadline and switches anyway. */
export function usePlayerQuality({
  hlsRef,
  hlsSessionRef,
  manualLevelRef,
  videoRef,
  setActiveQuality,
}: QualityParams) {
  const switchLevelWhenReady = useCallback(
    async (levelIndex: number) => {
      const hls = hlsRef.current;
      const session = hlsSessionRef.current;
      // `levelIndex` is the ladder index the poll URL is derived from; hls.js
      // may reorder levels, so resolve its index by height once and reuse it.
      const targetHlsIndex = resolveHlsLevelIndex(hls?.levels, session?.tiers, String(levelIndex));
      const tier = session?.tiers[levelIndex];
      // No session/tier yet, or the levels don't cover the choice — skip
      // rather than set a wrong index.
      if (!hls || !session || !tier || targetHlsIndex === null) return;
      const deadline = Date.now() + QUALITY_SWITCH_WAIT_MS;
      for (;;) {
        try {
          // Tier playlist through the generated client — m3u8 is text, not JSON.
          const res = await client.streaming.hls.path.get(
            session.sessionId,
            `${tier}/playlist.m3u8`,
            { cache: "no-store", parseAs: "text" },
          );
          if (typeof res.data === "string") {
            const windowEnd = playlistWindowEndSeconds(res.data);
            const position = videoRef.current?.currentTime ?? 0;
            if (windowEnd > position + QUALITY_SWITCH_LOOKAHEAD_S) break;
          }
        } catch {
          // Playlist not ready (or the session died) — poll again below.
        }
        if (Date.now() >= deadline) {
          // Deadline reached and the tier still doesn't cover the position —
          // switch anyway, best effort, if this choice is still current.
          if (manualLevelRef.current === String(levelIndex) && hlsRef.current === hls) {
            hls.nextLevel = targetHlsIndex;
          }
          return;
        }
        if (hlsRef.current !== hls) return;
        await new Promise((resolve) => setTimeout(resolve, QUALITY_SWITCH_POLL_MS));
      }
      // Only commit while this choice is still the user's and the session held.
      if (manualLevelRef.current !== String(levelIndex) || hlsRef.current !== hls) return;
      hls.nextLevel = targetHlsIndex;
    },
    [hlsRef, hlsSessionRef, manualLevelRef, videoRef],
  );

  const setQuality = useCallback(
    (id: string) => {
      manualLevelRef.current = id;
      // Reflect the CHOICE immediately — hls.js level events never drive the
      // highlight.
      setActiveQuality(id);
      const hls = hlsRef.current;
      if (!hls) return;
      if (id === AUTO_QUALITY_ID) {
        hls.nextLevel = -1;
        return;
      }
      // The quality id is the ladder index; the switch resolves hls.js's own
      // index from it by height.
      void switchLevelWhenReady(Number(id));
    },
    [switchLevelWhenReady, hlsRef, manualLevelRef, setActiveQuality],
  );

  return { setQuality };
}
