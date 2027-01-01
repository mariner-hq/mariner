import { useEffect, useRef } from "react";
import type { RefObject } from "react";
import type HlsType from "hls.js";
import type { Level } from "hls.js";
import type { components } from "@/types/api";

import { AUTO_QUALITY_ID, type QualityOption } from "@/features/player/hooks/use-player";
import { remuxStreamUrl, type PlaybackMode } from "@/features/player/lib/direct-play";
import { waitForManifestReady } from "@/features/player/lib/hls-manifest";
import { readyPlaylistLoader } from "@/features/player/lib/ready-playlist-loader";
import { hlsRemintTarget, isEvictedFragmentError } from "@/features/player/lib/hls-remint";
import type { MediaDispatch } from "@/features/player/lib/media-reducer";
import {
  MAX_FATAL_RECOVERIES,
  MAX_FRAGMENT_REMINT_ATTEMPTS,
} from "@/features/player/lib/player-constants";
import { attemptPlay } from "@/features/player/lib/player-utils";
import { qualityOptions } from "@/features/player/lib/quality-options";
import { resolveHlsLevelIndex } from "@/features/player/lib/hls-level-resolve";
import { strings } from "@/lib/strings";

interface PlaybackAttachParams {
  rollbackAudio?: RefObject<(() => void) | null>;
  recoveryTarget?: RefObject<number | null>;
  positionRef: RefObject<number>;
  playbackSync: boolean;
  videoRef: RefObject<HTMLVideoElement | null>;
  hlsRef: RefObject<HlsType | null>;
  activeItemId: string;
  mode: PlaybackMode;
  startSeconds: number | null;
  audioIndex?: number;
  /** Content-time anchor of the current window, used to rebase a fragment's
   *  media start when an evicted-fragment 404 forces a re-mint. */
  windowStartSeconds: number;
  /** Re-anchor the session at a content position (evicted-fragment re-mint). */
  setStartSeconds: (seconds: number) => void;
  hlsUrl: string | null;
  sessionId: string | undefined;
  /** The probed technical summary — remux mode builds its stream URL from the
   *  source codecs. */
  summary: components["schemas"]["TechnicalSummaryResponse"] | null;
  /** Bumps on every growing → finalized transition so this effect re-points src
   *  at the finalized file; not the finalized boolean, since a cache hit also
   *  finalizes. */
  remuxFinalizeTick: number;
  /** Latest finalized state, read at effect run time for the `final=1` buster. */
  remuxFinalizedRef: RefObject<boolean>;
  /** Ladder-order tiers from the session; manual choices are indices into it. */
  tiers: string[] | undefined;
  manualLevelRef: RefObject<string | null>;
  recoveriesRef: RefObject<number>;
  autoPlayRef: RefObject<boolean>;
  dispatch: MediaDispatch;
  setQualityLevels: (value: QualityOption[]) => void;
  /** Whether hls.js drives playback (false on Safari's native HLS) — the quality
   *  tab disables the ladder rather than presenting dead controls. */
  setQualityControllable: (value: boolean) => void;
}

/** Attaches the chosen playback mode to the video element, once the resume
 *  choice is made (startSeconds != null) and the mode is decided. */
export function usePlaybackAttach({
  rollbackAudio,
  recoveryTarget,
  positionRef,
  videoRef,
  hlsRef,
  activeItemId,
  playbackSync,
  mode,
  startSeconds,
  audioIndex,
  windowStartSeconds,
  setStartSeconds,
  hlsUrl,
  sessionId,
  summary: sourceSummary,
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
  const consecutiveRemintAttemptsRef = useRef(0);
  // Late technical metadata must not restart an already attached party HLS session.
  const summary = mode === "remux" ? sourceSummary : null;
  useEffect(() => {
    const video = videoRef.current;
    if (!video || !activeItemId || mode === null || startSeconds === null) return;
    const rollback = rollbackAudio?.current;
    const acceptAudio = () => {
      if (rollbackAudio && rollbackAudio.current === rollback) rollbackAudio.current = null;
    };

    if (mode === "direct" || mode === "remux") {
      if (!playbackSync) return;
      // The native element handles seeking; the resume position applies in
      // onCanPlay. Remux points at the server's Direct Stream URL anchored at
      // `startSeconds`; once finalized, `final=1` forces a re-fetch since a
      // same-URL src reassignment may hit the cache.
      dispatch({ type: "preparing", preparing: false });
      setQualityControllable(false);
      if (rollback) video.addEventListener("canplay", acceptAudio, { once: true });
      video.src =
        mode === "remux"
          ? `${remuxStreamUrl(activeItemId, summary, startSeconds, audioIndex)}&playback_sync=true${remuxFinalizedRef.current ? "&final=1" : ""}`
          : `/api/v1/items/${activeItemId}/stream?playback_sync=true`;
      return () => {
        video.removeEventListener("canplay", acceptAudio);
        video.removeAttribute("src");
        try {
          video.load();
        } catch {
          // jsdom's media element has no load() implementation.
        }
      };
    }

    if (!hlsUrl) return;

    // Aborts the readiness poll on unmount/session change; it may resolve after
    // cleanup and must not touch state or the video element.
    const abort = new AbortController();
    let master: string | undefined;
    // hls.js is loaded on demand (~185 kB gzip) so only transcoding pages pay for
    // it; the import runs parallel with the manifest poll.
    const hlsModulePromise = import("hls.js").then((m) => m.default);
    let hls: HlsType | null = null;
    let hlsClass: typeof HlsType | null = null;
    let disposed = false;
    // A function read, not a captured boolean, so closures can't be narrowed
    // away after cleanup — state setters must not fire past it.
    const isDisposed = () => disposed;

    const startPlayback = async () => {
      if (isDisposed()) return;
      dispatch({ type: "preparing", preparing: false });

      let Hls: typeof HlsType;
      try {
        Hls = (hlsClass ??= await hlsModulePromise);
      } catch {
        // The chunk failed to load — show the overlay instead of a black frame.
        if (!isDisposed()) {
          dispatch({ type: "error", message: strings.player.streamError });
        }
        return;
      }

      if (isDisposed()) return;
      if (Hls.isSupported()) {
        setQualityControllable(true);
        hls = new Hls({
          ...(master ? { loader: readyPlaylistLoader(Hls.DefaultConfig.loader, hlsUrl, master, abort.signal) } : {}),
          manifestLoadingMaxRetry: 8,
          manifestLoadingRetryDelay: 1000,
          levelLoadingMaxRetry: 4,
          fragLoadingMaxRetry: 4,
          // Keep a back-buffer so scrubbing back doesn't refetch segments.
          backBufferLength: 60,
          // The lazy transcode playlist has no ENDLIST until the file is done, so
          // hls.js treats it as live; anchoring to the window start gives VOD.
          startPosition: 0,
          // The transcode paces segments, so hls.js's ABR would measure ≈ each
          // tier's bitrate and self-lock at the bottom; seed a LAN estimate.
          // LEVELS_UPDATED forces the top tier anyway.
          abrEwmaDefaultEstimate: 10_000_000,
        });
        const hlsInstance = hls;
        hlsRef.current = hlsInstance;

        hlsInstance.on(Hls.Events.LEVELS_UPDATED, (_event, data) => {
          setQualityLevels(qualityOptions(data.levels));
          // Start at the TOP tier (by resolution/bitrate — the master lists
          // variants highest-first, so `length - 1` is the bottom, the old
          // 480p-at-start bug). A manual choice is reapplied after a re-mint.
          const chosen = manualLevelRef.current;
          if (chosen === null) {
            const score = (level: Level) => level.height * 100_000 + level.bitrate;
            let top = 0;
            for (let i = 1; i < data.levels.length; i++) {
              if (score(data.levels[i]) > score(data.levels[top])) top = i;
            }
            hlsInstance.currentLevel = top;
          } else if (chosen !== AUTO_QUALITY_ID) {
            // Reapply a manual choice: the quality id is a ladder index, but
            // hls.js reorders levels — resolve by height, not `Number(chosen)`.
            const resolved = resolveHlsLevelIndex(data.levels, tiers, chosen);
            if (resolved !== null) hlsInstance.currentLevel = resolved;
          }
        });
        hlsInstance.on(Hls.Events.FRAG_BUFFERED, () => {
          // Progress resets the consecutive-404 budget.
          consecutiveRemintAttemptsRef.current = 0;
        });
        // The selector reflects the USER's choice (Auto until they pick one);
        // LEVEL_SWITCHED stays unwired so ABR's transient picks don't fight the
        // forced top tier.
        hlsInstance.on(Hls.Events.ERROR, (_event, data) => {
          if (!data.fatal) return;
          const fragStart = data.frag?.start;
          if (
            isEvictedFragmentError(data) &&
            typeof fragStart === "number" &&
            consecutiveRemintAttemptsRef.current < MAX_FRAGMENT_REMINT_ATTEMPTS
          ) {
            consecutiveRemintAttemptsRef.current += 1;
            const target = hlsRemintTarget(windowStartSeconds, fragStart);
            autoPlayRef.current = !video.paused;
            dispatch({ type: "position", position: target });
            dispatch({ type: "preparing", preparing: true });
            setStartSeconds(target);
            return;
          }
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
        // Safari's native HLS — the browser picks the rendition, so the ladder is
        // informational only.
        setQualityControllable(false);
        video.src = hlsUrl;
      } else {
        dispatch({ type: "error", message: strings.player.streamError });
        return;
      }

      // Start from the window start once the stream is attachable; skipped when
      // a far-seek re-minted while paused.
      const target = recoveryTarget?.current;
      const recovering = target != null;
      // The server can back off an anchor near the end. Seek within the
      // returned window instead of replaying the backed-off interval.
      const offset = target == null ? 0 : Math.max(0, target - windowStartSeconds);
      const finish = () => {
        if (isDisposed() || recoveryTarget?.current !== target) return;
        if (offset > 0) {
          video.currentTime = offset;
          positionRef.current = offset;
        }
        if (recoveryTarget) recoveryTarget.current = null;
        acceptAudio();
        if (autoPlayRef.current) {
          void attemptPlay(video)?.catch(() => {
            if (recovering && !isDisposed() && video.paused) dispatch({ type: "pause" });
          });
        }
      };
      // Keep the content target authoritative through load(), including
      // pause saves and a second switch before the new source can play.
      if (rollback || offset > 0) {
        video.preload = "auto";
        video.addEventListener("canplay", finish, { once: true, signal: abort.signal });
      } else {
        finish();
      }
    };

    dispatch({ type: "preparing", preparing: true });
    if (!sessionId) {
      return () => {
        disposed = true;
        abort.abort();
      };
    }
    void waitForManifestReady(sessionId, "master.m3u8", {
      signal: abort.signal,
      onManifest: (text) => { master = text; },
    }).then((ready) => {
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
        hls.off(hlsClass.Events.FRAG_BUFFERED);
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
    rollbackAudio,
    positionRef,
    recoveryTarget,
    playbackSync,
    mode,
    startSeconds,
    audioIndex,
    windowStartSeconds,
    setStartSeconds,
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
