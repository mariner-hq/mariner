import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import type HlsType from "hls.js";
import type { Level } from "hls.js";
import type { components } from "@/types/api";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { clientSessionId } from "@/features/player/lib/client-session";
import { strings } from "@/lib/strings";
import {
  AUTO_QUALITY_ID,
  type QualityOption,
} from "@/features/player/hooks/use-player";
import {
  explainPlaybackMode,
  type PlaybackExplanation,
  type PlaybackMode,
} from "@/features/player/lib/direct-play";
import { resolveHlsLevelIndex } from "@/features/player/lib/hls-level-resolve";
import { hlsRemintTarget, isEvictedFragmentError } from "@/features/player/lib/hls-remint";
import { INITIAL_MEDIA, mediaReducer } from "@/features/player/lib/media-reducer";
import {
  HLS_END_RUNWAY_S,
  MAX_FATAL_RECOVERIES,
  MAX_FRAGMENT_REMINT_ATTEMPTS,
} from "@/features/player/lib/player-constants";
import { attemptPlay } from "@/features/player/lib/player-utils";
import { qualityOptions } from "@/features/player/lib/quality-options";
import { useGuestHls } from "@/features/guest/hooks/use-guest";
import { tokenInvalidReason, type GuestInvalidReason } from "@/features/guest/lib/guest-errors";

type TechnicalSummary = components["schemas"]["TechnicalSummaryResponse"];

/** Token-scoped stream URL; remux carries the anchor so the server starts there. */
function guestStreamUrl(
  token: string,
  itemId: string,
  summary: TechnicalSummary | null,
  mode: PlaybackMode,
  startSeconds: number,
): string {
  const base = `/api/v1/share/${encodeURIComponent(token)}/items/${encodeURIComponent(itemId)}/stream`;
  if (mode !== "remux") return base;
  const params = new URLSearchParams({ container: "mp4" });
  if (summary?.video_codec) params.set("video_codec", summary.video_codec);
  if (summary?.audio_codec) params.set("audio_codec", summary.audio_codec);
  if (startSeconds > 0) params.set("start_seconds", String(startSeconds));
  return `${base}?${params.toString()}`;
}

/** Poll interval for token validity during playback. Segments also surface a
 *  401, but a paused player requests none — this catches a revocation while paused. */
const TOKEN_POLL_MS = 20_000;

export interface GuestPlaybackOptions {
  token: string;
  itemId: string;
  /** The item detail has resolved — the <video> element is mounted. */
  ready: boolean;
  summary: TechnicalSummary | null;
  /** Selected embedded bitmap subtitle track to burn into an HLS transcode. */
  burnSubtitleId?: string | null;
}

/**
 * Guest playback: source selection, attach, transport, quality and revocation
 * detection, without the account-owned machinery (resume, next-up, markers).
 */
export function useGuestPlayback({
  token,
  itemId,
  ready,
  summary,
  burnSubtitleId = null,
}: GuestPlaybackOptions) {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const hlsRef = useRef<HlsType | null>(null);
  const levelsRef = useRef<Level[]>([]);
  const manualLevelRef = useRef<string | null>(null);
  const recoveriesRef = useRef(0);
  const consecutiveRemintAttemptsRef = useRef(0);
  const autoPlayRef = useRef(true);
  const sessionStartRef = useRef(0);
  const modeRef = useRef<PlaybackMode>(null);
  const volumeRef = useRef(INITIAL_MEDIA.volume);
  const mutedRef = useRef(INITIAL_MEDIA.muted);
  const videoErrorRef = useRef<string | null>(null);

  const [media, dispatch] = useReducer(mediaReducer, INITIAL_MEDIA);
  const [mode, setMode] = useState<PlaybackMode>(null);
  const [explanation, setExplanation] = useState<PlaybackExplanation | null>(null);
  /** Requested anchor for the current HLS/remux source (0 = start). */
  const [startSeconds, setStartSeconds] = useState(0);
  // The burn track applied to the current HLS query; updated together with the
  // anchor so a track change mints exactly one session at the current position.
  const [appliedBurn, setAppliedBurn] = useState<string | null>(burnSubtitleId);
  const [reloadKey, setReloadKey] = useState(0);
  const [authError, setAuthError] = useState<GuestInvalidReason | null>(null);
  const [ended, setEnded] = useState(false);
  const [qualityLevels, setQualityLevels] = useState<QualityOption[]>([]);
  const [activeQuality, setActiveQuality] = useState<string>(AUTO_QUALITY_ID);
  const [qualityControllable, setQualityControllable] = useState(false);

  modeRef.current = mode;
  volumeRef.current = media.volume;
  mutedRef.current = media.muted;
  videoErrorRef.current = media.videoError;

  const hls = useGuestHls(
    token,
    itemId,
    mode === "hls" ? startSeconds : null,
    mode === "hls" ? appliedBurn : null,
  );
  const sessionStart = mode === "hls" ? (hls.data?.start_seconds ?? startSeconds) : startSeconds;
  sessionStartRef.current = sessionStart;

  /** Re-validate the token; null means fine or an inconclusive check. */
  const checkAuth = useCallback(async (): Promise<GuestInvalidReason | null> => {
    try {
      assertOk(await client.share.getById.get(token));
      return null;
    } catch (error) {
      const reason = tokenInvalidReason(error);
      if (reason) setAuthError(reason);
      return reason;
    }
  }, [token]);

  // Decide direct/remux/HLS once the item + cached probe are ready. `ready`
  // gates it because `explainPlaybackMode` needs the mounted <video> for
  // `canPlayType`; a null element would force HLS for playable media.
  useEffect(() => {
    if (!ready) return;
    const decided = explainPlaybackMode(videoRef.current, summary);
    setMode(decided.mode);
    setExplanation(decided);
  }, [ready, summary, reloadKey]);

  // Changing which bitmap track is burned in needs a fresh HLS session anchored
  // at the current content position. Direct/remux never burns, so only track the
  // selection there and apply it if HLS playback begins.
  useEffect(() => {
    const next = burnSubtitleId ?? null;
    if (mode !== "hls") {
      if (appliedBurn !== next) setAppliedBurn(next);
      return;
    }
    if (appliedBurn === next) return;
    const video = videoRef.current;
    const current = (video?.currentTime ?? 0) + sessionStartRef.current;
    const total = hls.data?.duration_seconds ?? 0;
    const capped =
      total > 0
        ? Math.min(Math.max(0, current), Math.max(0, total - HLS_END_RUNWAY_S))
        : Math.max(0, current);
    autoPlayRef.current = video ? !video.paused : true;
    dispatch({ type: "position", position: capped });
    dispatch({ type: "preparing", preparing: true });
    setAppliedBurn(next);
    setStartSeconds(capped);
  }, [burnSubtitleId, mode, appliedBurn, hls.data?.duration_seconds]);

  useEffect(() => {
    if (mode !== "hls") return;
    dispatch({ type: "preparing", preparing: hls.isPending || !hls.data });
  }, [mode, hls.isPending, hls.data]);

  // A failed mint is a dead token (honest revoked/expired copy) or a real failure.
  useEffect(() => {
    if (mode !== "hls" || !hls.isError) return;
    const reason = tokenInvalidReason(hls.error);
    if (reason) setAuthError(reason);
    else dispatch({ type: "error", message: strings.player.hlsSessionFailed });
  }, [mode, hls.isError, hls.error]);

  useEffect(() => {
    const video = videoRef.current;
    if (!video || !ready || mode === null) return;

    if (mode === "direct" || mode === "remux") {
      hlsRef.current?.destroy();
      hlsRef.current = null;
      sessionStartRef.current = mode === "remux" ? startSeconds : 0;
      setQualityControllable(false);
      setEnded(false);
      video.src = guestStreamUrl(token, itemId, summary, mode, startSeconds);
      dispatch({ type: "preparing", preparing: false });
      if (autoPlayRef.current) void attemptPlay(video)?.catch(() => undefined);
      return () => {
        video.removeAttribute("src");
        try {
          video.load();
        } catch {
          // jsdom's media element has no load() implementation.
        }
      };
    }

    const hlsUrl = hls.data?.master_playlist_url;
    if (!hlsUrl) return;

    let disposed = false;
    let instance: HlsType | null = null;
    let hlsClass: typeof HlsType | null = null;
    const hlsModulePromise = import("hls.js").then((module) => module.default);
    const isDisposed = () => disposed;

    void (async () => {
      let Hls: typeof HlsType;
      try {
        Hls = await hlsModulePromise;
      } catch {
        if (!isDisposed()) dispatch({ type: "error", message: strings.player.streamError });
        return;
      }
      if (isDisposed()) return;
      dispatch({ type: "preparing", preparing: false });
      setEnded(false);

      if (Hls.isSupported()) {
        setQualityControllable(true);
        instance = new Hls({
          manifestLoadingMaxRetry: 8,
          manifestLoadingRetryDelay: 1000,
          levelLoadingMaxRetry: 4,
          fragLoadingMaxRetry: 4,
          backBufferLength: 60,
          startPosition: 0,
          abrEwmaDefaultEstimate: 10_000_000,
        });
        hlsClass = Hls;
        hlsRef.current = instance;
        const hlsInstance = instance;

        hlsInstance.on(Hls.Events.LEVELS_UPDATED, (_event, data) => {
          levelsRef.current = data.levels;
          setQualityLevels(qualityOptions(data.levels));
          const chosen = manualLevelRef.current;
          if (chosen === null) {
            const score = (level: Level) => level.height * 100_000 + level.bitrate;
            let top = 0;
            for (let index = 1; index < data.levels.length; index += 1) {
              if (score(data.levels[index]) > score(data.levels[top])) top = index;
            }
            hlsInstance.currentLevel = top;
          } else if (chosen !== AUTO_QUALITY_ID) {
            const resolved = resolveHlsLevelIndex(data.levels, hls.data?.active_tiers, chosen);
            if (resolved !== null) hlsInstance.currentLevel = resolved;
          }
        });

        hlsInstance.on(Hls.Events.FRAG_BUFFERED, () => {
          // Progress resets the consecutive-404 budget.
          consecutiveRemintAttemptsRef.current = 0;
        });
        hlsInstance.on(Hls.Events.ERROR, (_event, data) => {
          if (!data.fatal) return;
          // A revoked/expired token surfaces as a 401 — show the honest link state,
          // not "playback failed".
          if (data.response?.code === 401) {
            void checkAuth();
            return;
          }
          const fragStart = data.frag?.start;
          if (
            isEvictedFragmentError(data) &&
            typeof fragStart === "number" &&
            consecutiveRemintAttemptsRef.current < MAX_FRAGMENT_REMINT_ATTEMPTS
          ) {
            consecutiveRemintAttemptsRef.current += 1;
            const target = hlsRemintTarget(sessionStartRef.current, fragStart);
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
        setQualityControllable(false);
        video.src = hlsUrl;
      } else {
        dispatch({ type: "error", message: strings.player.streamError });
        return;
      }

      if (autoPlayRef.current) void attemptPlay(video)?.catch(() => undefined);
    })();

    return () => {
      disposed = true;
      if (instance && hlsClass) {
        instance.off(hlsClass.Events.LEVELS_UPDATED);
        instance.off(hlsClass.Events.FRAG_BUFFERED);
        instance.off(hlsClass.Events.ERROR);
        instance.destroy();
      }
      hlsRef.current = null;
      video.removeAttribute("src");
      try {
        video.load();
      } catch {
        // jsdom's media element has no load() implementation.
      }
    };
    // `hls.data?.active_tiers` is read for manual level reapplication.
  }, [
    token,
    itemId,
    ready,
    mode,
    startSeconds,
    summary,
    hls.data?.master_playlist_url,
    hls.data?.start_seconds,
    hls.data?.active_tiers,
    reloadKey,
    checkAuth,
  ]);

  // Native media events → the shared media reducer; no resume/next-up/markers.
  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    video.volume = volumeRef.current / 100;
    video.muted = mutedRef.current;

    const onPlay = () => dispatch({ type: "play" });
    const onPause = () => dispatch({ type: "pause" });
    const onTime = () =>
      dispatch({ type: "position", position: video.currentTime + sessionStartRef.current });
    const onProgress = () => {
      if (video.buffered.length > 0) {
        dispatch({
          type: "buffered",
          buffered: video.buffered.end(video.buffered.length - 1) + sessionStartRef.current,
        });
      }
    };
    const onDuration = () => {
      // HLS duration comes from the mint (the element sees the growing window).
      if (modeRef.current === "hls") return;
      if (Number.isFinite(video.duration) && video.duration > 0) {
        dispatch({ type: "duration", duration: video.duration });
      }
    };
    const onWaiting = () => dispatch({ type: "waiting" });
    const onReady = () => dispatch({ type: "ready" });
    const onVolume = () =>
      dispatch({ type: "volume", volume: Math.round(video.volume * 100), muted: video.muted });
    const onEnded = () => {
      dispatch({ type: "ended" });
      setEnded(true);
    };
    const onError = () => {
      if (videoErrorRef.current) return;
      // A revoked link also fails the media element (401); re-validate before deciding.
      void checkAuth().then((reason) => {
        if (!reason) dispatch({ type: "error", message: strings.player.streamError });
      });
    };

    video.addEventListener("play", onPlay);
    video.addEventListener("pause", onPause);
    video.addEventListener("timeupdate", onTime);
    video.addEventListener("progress", onProgress);
    video.addEventListener("durationchange", onDuration);
    video.addEventListener("waiting", onWaiting);
    video.addEventListener("canplay", onReady);
    video.addEventListener("playing", onReady);
    video.addEventListener("seeked", onReady);
    video.addEventListener("volumechange", onVolume);
    video.addEventListener("ended", onEnded);
    video.addEventListener("error", onError);

    return () => {
      video.removeEventListener("play", onPlay);
      video.removeEventListener("pause", onPause);
      video.removeEventListener("timeupdate", onTime);
      video.removeEventListener("progress", onProgress);
      video.removeEventListener("durationchange", onDuration);
      video.removeEventListener("waiting", onWaiting);
      video.removeEventListener("canplay", onReady);
      video.removeEventListener("playing", onReady);
      video.removeEventListener("seeked", onReady);
      video.removeEventListener("volumechange", onVolume);
      video.removeEventListener("ended", onEnded);
      video.removeEventListener("error", onError);
    };
  }, [itemId, ready, checkAuth]);

  useEffect(() => {
    if (!authError) return;
    try {
      videoRef.current?.pause();
    } catch {
      // jsdom's media element has no pause() implementation.
    }
    hlsRef.current?.destroy();
    hlsRef.current = null;
  }, [authError]);

  // Proactive poll — a paused player requests no segments, so the 401 path never fires.
  useEffect(() => {
    if (!token) return;
    const tick = () => {
      if (document.visibilityState === "visible" && !authError) void checkAuth();
    };
    const interval = setInterval(tick, TOKEN_POLL_MS);
    const onVisible = () => {
      if (document.visibilityState === "visible" && !authError) void checkAuth();
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      clearInterval(interval);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [token, authError, checkAuth]);

  // Release the HLS transcode on unmount / when the session is replaced.
  useEffect(() => {
    const sessionId = hls.data?.session_id;
    return () => {
      if (sessionId) {
        void client.share.hls.deleteById.delete(
          token,
          sessionId,
          { client_session_id: clientSessionId() },
          { keepalive: true },
        );
      }
    };
  }, [token, hls.data?.session_id]);

  const togglePlay = useCallback(() => {
    const video = videoRef.current;
    if (!video) return;
    if (video.paused) {
      void attemptPlay(video)?.catch(() => undefined);
    } else {
      try {
        video.pause();
      } catch {
        // jsdom's media element has no pause() implementation.
      }
    }
  }, []);

  const seek = useCallback((seconds: number) => {
    const video = videoRef.current;
    if (!video) return;
    const target = Math.max(0, seconds);
    if (modeRef.current === "hls") {
      const windowStart = sessionStartRef.current;
      const windowEnd = windowStart + (Number.isFinite(video.duration) ? video.duration : 0);
      const insideWindow = target >= windowStart && (video.duration <= 0 || target <= windowEnd);
      if (insideWindow) {
        video.currentTime = target - windowStart;
      } else {
        autoPlayRef.current = true;
        dispatch({ type: "preparing", preparing: true });
        setStartSeconds(target);
      }
      return;
    }
    if (modeRef.current === "remux") {
      autoPlayRef.current = true;
      dispatch({ type: "preparing", preparing: true });
      setStartSeconds(target);
      return;
    }
    video.currentTime = target;
  }, []);

  const replay = useCallback(() => {
    setEnded(false);
    seek(0);
    // On an HLS re-mint the new session auto-plays; on direct, start now.
    const video = videoRef.current;
    if (modeRef.current === "direct" && video) {
      void attemptPlay(video)?.catch(() => undefined);
    }
  }, [seek]);

  const forward = useCallback(() => {
    const video = videoRef.current;
    if (video) seek(video.currentTime + sessionStartRef.current + 10);
  }, [seek]);

  const setVolume = useCallback((value: number) => {
    const video = videoRef.current;
    if (!video) return;
    const clamped = Math.min(100, Math.max(0, value));
    video.volume = clamped / 100;
    if (clamped > 0) video.muted = false;
  }, []);

  const toggleMute = useCallback(() => {
    const video = videoRef.current;
    if (video) video.muted = !video.muted;
  }, []);

  const toggleFullscreen = useCallback(() => {
    if (document.fullscreenElement) {
      void document.exitFullscreen();
    } else {
      void stageRef.current?.requestFullscreen();
    }
  }, []);

  useEffect(() => {
    const onChange = () =>
      dispatch({ type: "fullscreen", isFullscreen: document.fullscreenElement != null });
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, []);

  const retry = useCallback(() => {
    recoveriesRef.current = 0;
    dispatch({ type: "dismissError" });
    setAuthError(null);
    if (modeRef.current === "hls") void hls.refetch();
    setReloadKey((key) => key + 1);
  }, [hls]);

  const setQuality = useCallback(
    (id: string) => {
      manualLevelRef.current = id;
      setActiveQuality(id);
      const instance = hlsRef.current;
      if (!instance) return;
      if (id === AUTO_QUALITY_ID) {
        instance.currentLevel = -1;
        return;
      }
      const resolved = resolveHlsLevelIndex(levelsRef.current, hls.data?.active_tiers, id);
      if (resolved !== null) instance.currentLevel = resolved;
    },
    [hls.data?.active_tiers],
  );

  const duration = mode === "hls" && hls.data ? hls.data.duration_seconds : media.duration;

  return {
    videoRef,
    stageRef,
    media,
    duration,
    sessionStart,
    mode,
    explanation,
    authError,
    ended,
    qualityLevels,
    activeQuality,
    qualityControllable,
    setQuality,
    togglePlay,
    seek,
    replay,
    forward,
    setVolume,
    toggleMute,
    toggleFullscreen,
    retry,
  };
}
