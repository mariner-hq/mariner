import { useCallback } from "react";
import type { Dispatch, RefObject, SetStateAction } from "react";
import type HlsType from "hls.js";

import { AUTO_QUALITY_ID } from "@/features/player/hooks/use-player";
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

/** Sum of a variant playlist's segment durations — the transcoded window's
 *  end in media-time seconds. The lazy transcode appends a segment only once
 *  it's fully written, so this is also "how far the tier is ready". Scans the
 *  string instead of splitting it — the poll runs every 500 ms during a
 *  quality switch. */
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

/**
 * Quality selection — the smooth switch waits until the target tier's
 * segment covers the current position before committing, so the current
 * quality keeps playing the whole time (no buffer flush, no stall on the
 * transcode); gives up after the deadline and switches anyway, best effort.
 */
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
      const tier = session?.tiers[levelIndex];
      if (!hls || !session || !tier) {
        if (hls) hls.nextLevel = levelIndex;
        return;
      }
      const deadline = Date.now() + QUALITY_SWITCH_WAIT_MS;
      for (;;) {
        try {
          // Tier playlist through the generated client (ADR-044); parseAs
          // text — m3u8 is a text media format, not JSON.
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
          // Deadline reached with the tier still not covering the position —
          // switch anyway, best effort, when this choice and session are
          // still current.
          if (manualLevelRef.current === String(levelIndex) && hlsRef.current === hls) {
            hls.nextLevel = levelIndex;
          }
          return;
        }
        if (hlsRef.current !== hls) return;
        await new Promise((resolve) => setTimeout(resolve, QUALITY_SWITCH_POLL_MS));
      }
      // Only commit when this choice is still the user's and the session
      // didn't change while we waited.
      if (manualLevelRef.current !== String(levelIndex) || hlsRef.current !== hls) return;
      hls.nextLevel = levelIndex;
    },
    [hlsRef, hlsSessionRef, manualLevelRef, videoRef],
  );

  const setQuality = useCallback(
    (id: string) => {
      manualLevelRef.current = id;
      // Reflect the CHOICE in the selector immediately — hls.js level events
      // never drive the highlight.
      setActiveQuality(id);
      const hls = hlsRef.current;
      if (!hls) return;
      const target = id === AUTO_QUALITY_ID ? -1 : Number(id);
      if (target === -1) {
        hls.nextLevel = -1;
        return;
      }
      void switchLevelWhenReady(target);
    },
    [switchLevelWhenReady, hlsRef, manualLevelRef, setActiveQuality],
  );

  return { setQuality };
}
