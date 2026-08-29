import { useEffect } from "react";
import type { RefObject } from "react";
import type HlsType from "hls.js";
import type { Level } from "hls.js";
import type { components } from "@/types/api";

import { AUTO_QUALITY_ID, type QualityOption } from "@/features/player/hooks/use-player";
import { remuxStreamUrl, type PlaybackMode } from "@/features/player/lib/direct-play";
import { waitForManifestReady } from "@/features/player/lib/hls-manifest";
import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import { MAX_FATAL_RECOVERIES } from "@/features/player/lib/player-constants";
import { attemptPlay } from "@/features/player/lib/player-utils";
import { qualityOptions } from "@/features/player/lib/quality-options";
import { resolveHlsLevelIndex } from "@/features/player/lib/hls-level-resolve";
import { strings } from "@/lib/strings";

interface PlaybackAttachParams {
  videoRef: RefObject<HTMLVideoElement | null>;
  hlsRef: RefObject<HlsType | null>;
  activeItemId: string;
  mode: PlaybackMode;
  startSeconds: number | null;
  hlsUrl: string | null;
  sessionId: string | undefined;
  /** The probed technical summary — remux mode builds its stream URL from
   *  the source codecs (`/stream?container=mp4&video_codec=…&audio_codec=…`). */
  summary: components["schemas"]["TechnicalSummaryResponse"] | null;
  /** Monotonic bump on every real growing → finalized transition (WI-5 v2):
   *  re-runs this effect so the src is re-pointed at the finalized file.
   *  Deliberately NOT the finalized boolean — a cache-hit play finalizes too,
   *  and its src is already correct (no reload blip). */
  remuxFinalizeTick: number;
  /** Latest finalized state (ref) — read at effect run time to decide the
   *  `final=1` cache-buster, without re-running on the boolean itself. */
  remuxFinalizedRef: RefObject<boolean>;
  /** The ladder-order active tiers from the session response — manual quality
   *  choices are ladder indices into it, resolved to an hls.js level by height. */
  tiers: string[] | undefined;
  manualLevelRef: RefObject<string | null>;
  recoveriesRef: RefObject<number>;
  autoPlayRef: RefObject<boolean>;
  dispatch: MediaDispatch;
  setQualityLevels: (value: QualityOption[]) => void;
  /** Whether hls.js is driving playback (false on Safari's native HLS, where
   *  manual variant selection is impossible). The quality tab reads it to
   *  disable the ladder honestly instead of presenting dead controls. */
  setQualityControllable: (value: boolean) => void;
}

/**
 * Playback attach: direct play (native element + server Range streaming),
 * remux/Direct Stream (same native element, the server's cached fMP4), or
 * HLS (lazy transcode). Only runs once the resume choice has been made
 * (startSeconds != null) and the mode is decided.
 */
export function usePlaybackAttach({
  videoRef,
  hlsRef,
  activeItemId,
  mode,
  startSeconds,
  hlsUrl,
  sessionId,
  summary,
  tiers,
  manualLevelRef,
  recoveriesRef,
  autoPlayRef,
  dispatch,
  setQualityLevels,
  setQualityControllable,
  remuxFinalizeTick,
  remuxFinalizedRef,
}: PlaybackAttachParams) {
  useEffect(() => {
    const video = videoRef.current;
    if (!video || !activeItemId || mode === null || startSeconds === null) return;

    if (mode === "direct" || mode === "remux") {
      // The native element handles seeking; resume positions apply once the
      // metadata arrives (pendingSeek consumed in onCanPlay). Neither direct
      // play nor remux has a rendition ladder to control. Remux points at the
      // server's Direct Stream URL, anchored at `startSeconds` (WI-5 v2: the
      // background job fast-seeks there); once the growing file is finalized
      // the same URL serves the Range-able fMP4 — `final=1` forces the
      // browser to re-fetch it (a same-URL src reassignment may hit the
      // cache, and the flip is exactly the point).
      dispatch({ type: "preparing", preparing: false });
      setQualityControllable(false);
      // `startSeconds` is narrowed to non-null by the early return above — the
      // anchored remux always has a concrete window start. `final=1` forces
      // the browser to re-fetch the finalized file (a same-URL src
      // reassignment may hit the cache, and the flip is exactly the point).
      video.src =
        mode === "remux"
          ? `${remuxStreamUrl(activeItemId, summary, startSeconds)}${remuxFinalizedRef.current ? "&final=1" : ""}`
          : `/api/v1/items/${activeItemId}/stream`;
      return () => {
        video.removeAttribute("src");
        try {
          video.load();
        } catch {
          // jsdom's media element has no load() implementation.
        }
      };
    }

    if (!hlsUrl) return;

    // Aborts the readiness poll on unmount/session change; the poll promise
    // resolves after cleanup and must not touch state or the video element.
    const abort = new AbortController();
    // hls.js is loaded on demand: its chunk is ~185 kB gzip, and the bundle
    // must not pay that on every page load for every user — only when an
    // item actually transcodes (direct play never needs it). The import
    // starts in parallel with the manifest poll so the chunk fetch doesn't
    // delay the first frame.
    const hlsModulePromise = import("hls.js").then((m) => m.default);
    let hls: HlsType | null = null;
    let hlsClass: typeof HlsType | null = null;
    let disposed = false;
    // Read through a function so closures can't be narrowed away: the cleanup
    // may have run (unmount while the chunk loads) and the state setters must
    // not fire after it.
    const isDisposed = () => disposed;

    const startPlayback = async () => {
      if (isDisposed()) return;
      dispatch({ type: "preparing", preparing: false });

      let Hls: typeof HlsType;
      try {
        Hls = (hlsClass ??= await hlsModulePromise);
      } catch {
        // The hls.js chunk failed to load — surface the failure overlay
        // instead of hanging on a black frame.
        if (!isDisposed()) {
          dispatch({ type: "error", message: strings.player.streamError });
        }
        return;
      }

      if (Hls.isSupported()) {
        setQualityControllable(true);
        hls = new Hls({
          manifestLoadingMaxRetry: 8,
          manifestLoadingRetryDelay: 1000,
          levelLoadingMaxRetry: 4,
          fragLoadingMaxRetry: 4,
          // Keep a back-buffer so scrubbing back doesn't refetch segments.
          backBufferLength: 60,
          // The lazy transcode playlist has no ENDLIST until the file is
          // done, so hls.js treats it as live; anchoring to the window start
          // gives VOD behavior (start at 0 / at the resume point).
          startPosition: 0,
          // The transcode paces segment delivery, so hls.js's ABR measures
          // ≈ each tier's own bitrate and would self-lock at the bottom.
          // Seed a realistic LAN estimate so the initial pick is sane; the
          // LEVELS_UPDATED handler forces the top tier by default anyway.
          abrEwmaDefaultEstimate: 10_000_000,
        });
        const hlsInstance = hls;
        hlsRef.current = hlsInstance;

        hlsInstance.on(Hls.Events.LEVELS_UPDATED, (_event, data) => {
          setQualityLevels(qualityOptions(data.levels));
          // Start at the TOP tier unless the user already chose a level: for
          // a just-in-time transcode the ABR self-locks at whatever tier it
          // starts on, and the master lists variants highest-first, so
          // `levels.length - 1` would be the BOTTOM tier (the old 480p-at-
          // start bug). Pick the top by resolution/bitrate, not position. A
          // manual choice is reapplied so a re-mint doesn't forget it.
          const chosen = manualLevelRef.current;
          if (chosen === null) {
            const score = (level: Level) => level.height * 100_000 + level.bitrate;
            let top = 0;
            for (let i = 1; i < data.levels.length; i++) {
              if (score(data.levels[i]) > score(data.levels[top])) top = i;
            }
            hlsInstance.currentLevel = top;
          } else if (chosen !== AUTO_QUALITY_ID) {
            // Reapply a manual choice. The quality id is a ladder index, but
            // hls.js reorders levels, so resolve the level index by matching
            // the chosen tier's height instead of trusting `Number(chosen)`.
            const resolved = resolveHlsLevelIndex(data.levels, tiers, chosen);
            if (resolved !== null) hlsInstance.currentLevel = resolved;
          }
        });
        // The selector reflects the USER's choice (Auto until they pick one) —
        // LEVEL_SWITCHED is deliberately not wired up: the forced top tier at
        // start is a playback decision, and ABR's transient picks would only
        // fight the highlight.
        hlsInstance.on(Hls.Events.ERROR, (_event, data) => {
          if (!data.fatal) return;
          const recoverable =
            data.type === Hls.ErrorTypes.NETWORK_ERROR || data.type === Hls.ErrorTypes.MEDIA_ERROR;
          if (recoverable && recoveriesRef.current < MAX_FATAL_RECOVERIES) {
            recoveriesRef.current += 1;
            if (data.type === Hls.ErrorTypes.MEDIA_ERROR) hlsInstance.recoverMediaError();
            hlsInstance.startLoad();
            return;
          }
          dispatch({ type: "error", message: strings.player.streamError });
        });

        hlsInstance.loadSource(hlsUrl);
        hlsInstance.attachMedia(video);
      } else if (video.canPlayType("application/vnd.apple.mpegurl") !== "") {
        // Safari's native HLS — no hls.js needed. Variant selection is the
        // browser's job; the quality ladder is informational, not interactive.
        setQualityControllable(false);
        video.src = hlsUrl;
      } else {
        dispatch({ type: "error", message: strings.player.streamError });
        return;
      }

      // Start playing from the window start once the stream is attachable —
      // either because the user chose resume/restart, or because there was
      // nothing to resume. Skipped when a far-seek re-minted while paused.
      if (autoPlayRef.current) {
        void attemptPlay(video)?.catch(() => {
          // Autoplay blocked (or not ready yet) — the play button stays visible.
        });
      }
    };

    dispatch({ type: "preparing", preparing: true });
    if (!sessionId) {
      return () => {
        disposed = true;
        abort.abort();
      };
    }
    void waitForManifestReady(sessionId, "master.m3u8", { signal: abort.signal }).then((ready) => {
      if (isDisposed()) return;
      if (!ready) {
        dispatch({ type: "preparing", preparing: false });
        dispatch({ type: "error", message: strings.player.streamTimeout });
        return;
      }
      void startPlayback();
    });

    return () => {
      disposed = true;
      abort.abort();
      if (hls && hlsClass) {
        hls.off(hlsClass.Events.LEVELS_UPDATED);
        hls.off(hlsClass.Events.ERROR);
        hls.destroy();
      }
      hlsRef.current = null;
      video.removeAttribute("src");
      try {
        video.load();
      } catch {
        // jsdom's media element has no load() implementation.
      }
    };
  }, [
    activeItemId,
    mode,
    startSeconds,
    hlsUrl,
    sessionId,
    summary,
    tiers,
    videoRef,
    hlsRef,
    manualLevelRef,
    recoveriesRef,
    autoPlayRef,
    dispatch,
    setQualityLevels,
    setQualityControllable,
    remuxFinalizeTick,
    remuxFinalizedRef,
  ]);
}
