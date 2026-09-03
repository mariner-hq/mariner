import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import type { ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type HlsType from "hls.js";
import { client } from "@/lib/client";
import {
  decidePlaybackMode,
  type PlaybackMode,
} from "@/features/player/lib/direct-play";
import { INITIAL_MEDIA, mediaReducer } from "@/features/player/lib/media-reducer";
import { SESSION_KEEPALIVE_MS } from "@/features/player/lib/player-constants";
import { BASE_LIVE, isResumable, isServableSubtitleFormat, type LiveState } from "@/features/player/lib/player-utils";
import { takePlaybackLaunch } from "@/features/player/lib/playback-launch";
import { qualityOptionsFromTiers } from "@/features/player/lib/quality-options";
import { cn } from "@/lib/utils";
import { useChromeState } from "@/features/player/hooks/use-chrome-state";
import { skipActionRef } from "@/features/player/hooks/use-skip-marker";
import {
  AUTO_QUALITY_ID,
  PlayerContext,
  PlayerPositionContext,
  type PlayerContextValue,
  type QualityOption,
} from "@/features/player/hooks/use-player";
import { usePlayerData } from "@/features/player/hooks/use-player-data";
import { usePlayerQuality } from "@/features/player/hooks/use-player-quality";
import { usePlayerSession } from "@/features/player/hooks/use-player-session";
import { usePlayerShortcuts } from "@/features/player/hooks/use-player-shortcuts";
import { usePlayerTransport } from "@/features/player/hooks/use-player-transport";
import { usePlayerVolume } from "@/features/player/hooks/use-player-volume";
import { usePlaybackAttach } from "@/features/player/hooks/use-playback-attach";
import { usePositionPersistence } from "@/features/player/hooks/use-position-persistence";
import { useRemuxFinalizePoll } from "@/features/player/hooks/use-remux-finalize";
import { useSubtitleState } from "@/features/player/hooks/use-subtitle-state";
import { useVideoEvents } from "@/features/player/hooks/use-video-events";
import { MiniPlayer } from "@/features/player/components/MiniPlayer";
import { PlayerShell } from "@/features/player/components/PlayerShell";
import { SubtitleLayer } from "@/features/player/components/SubtitleLayer";

/* ------------------------------------------------------------------ */
/*  Provider                                                           */
/* ------------------------------------------------------------------ */

/**
 * The player's playback orchestrator (ADR-037/033): owns every data fetch,
 * the playback lifecycle, position persistence, and the UI state the chrome
 * components consume.
 *
 * Mounted at the auth-guard level (not inside the player route) so the
 * `<video>` element and the HLS session survive navigation: the player page
 * is chrome, and the mini-player floats over the rest of the app with the
 * same playback.
 *
 * Playback is transparent to the user: compatible sources direct-play the
 * file (native seek, no transcode); everything else streams via HLS, where
 * sessions start at `startSeconds` (resume position / far-seek target) so
 * the server fast-forwards the transcode there. In HLS mode the media
 * element's time is relative to the session window, so every position the
 * UI shows or persists is content time = media time + `startSeconds`; in
 * direct mode the window offset is always 0.
 */
export function PlayerProvider({ children }: { children: ReactNode }) {
  const queryClient = useQueryClient();
  const [activeItemId, setActiveItemId] = useState("");
  /** The session's start offset in content seconds; `null` = not decided yet
   *  (the resume dialog is still up, no playback has been started). */
  const [startSeconds, setStartSeconds] = useState<number | null>(null);
  const [isMini, setIsMini] = useState(false);
  /** How this item plays: decided from the browser's codec support. */
  const [mode, setMode] = useState<PlaybackMode>(null);

  /* ---- Server data ---- */
  const {
    item,
    itemLoading,
    technicalInfo,
    technicalInfoError,
    hlsSession,
    hlsLoading,
    hlsError,
    refetchHls,
    subtitleTracks,
    trickplay,
    markers,
    nextUp,
    nextUpDurationMinutes,
    playbackState,
    playbackStateLoading,
    season,
    nextUpSeason,
    savePosition,
  } = usePlayerData(activeItemId, startSeconds, mode);

  /* ---- Refs ---- */
  const videoRef = useRef<HTMLVideoElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const hlsRef = useRef<HlsType | null>(null);
  /** The live HLS session (id + ladder order) — the smooth-switch wait reads
   *  the target tier's playlist URL from it. Synced every render. */
  const hlsSessionRef = useRef<{ sessionId: string; tiers: string[] } | null>(null);

  const liveRef = useRef<LiveState>({ ...BASE_LIVE });
  const unmountRef = useRef({ itemId: "", duration: 0, startSeconds: 0 });
  const positionRef = useRef(0); // media time
  /** Media-time length of the transcode window (HLS) or the full duration
   *  (direct); the seek-edge and duration-fallback source. */
  const totalDurationRef = useRef(0);
  /** Resume position applied after direct-play metadata arrives. */
  const pendingSeekRef = useRef<number | null>(null);
  const playingRef = useRef(false);
  const wasPlayingRef = useRef(false);
  /** Play (after the stream is attachable) once playback should start. Set
   *  by the resume choice and by far-seeks that happen while playing. */
  const autoPlayRef = useRef(false);
  const recoveriesRef = useRef(0);
  const volumeRef = useRef(70);
  const mutedRef = useRef(false);
  /** The user's manual quality choice, or null when none (start at max). */
  const manualLevelRef = useRef<string | null>(null);
  const endSessionRef = useRef<() => void>(() => {});
  const modeRef = useRef<PlaybackMode>(null);
  /** True once a growing remux (Direct Stream, WI-5 v2) became finalized —
   *  native seeking is re-enabled and the src is re-pointed at the finalized
   *  file. Synced every render for the transport/attach effects. */
  const remuxFinalizedRef = useRef(false);

  // Keep the latest-value snapshot in sync every render.
  useEffect(() => {
    playingRef.current = playing;
    modeRef.current = mode;
    hlsSessionRef.current = hlsSession
      ? { sessionId: hlsSession.session_id, tiers: hlsSession.active_tiers }
      : null;
    // The content-time offset only applies to session windows (media time is
    // relative to the window start). Direct play seeks natively — media time
    // IS content time — so the offset is always 0 there; otherwise a direct
    // resume at 754s would double-count every position and inflate the
    // duration by the resume offset. Remux (Direct Stream, WI-5 v2) is an
    // ANCHORED window like HLS — media 0 = content `startSeconds` — so it
    // carries the same offset (0 for a full play, i.e. identical to v1).
    const offset = modeRef.current === "direct" ? 0 : (startSeconds ?? 0);
    liveRef.current = {
      itemId: activeItemId,
      startSeconds: offset,
      totalDuration: totalDurationRef.current,
      mediaWindowEnd: liveRef.current.mediaWindowEnd,
      nextUp: nextUp ?? null,
    };
    unmountRef.current = {
      itemId: activeItemId,
      duration: totalDurationRef.current,
      startSeconds: offset,
    };
    // The video event-wiring effect applies the current volume/mute to a
    // freshly mounted element without subscribing to volume/muted state
    // changes (those flow through setVolume/onVolumeChange directly).
    volumeRef.current = volume;
    mutedRef.current = muted;
    remuxFinalizedRef.current = remuxFinalized;
  });

  /* ---- Media state (driven by <video> events via the reducer) ---- */
  const [media, dispatch] = useReducer(mediaReducer, INITIAL_MEDIA);
  const {
    playing,
    position,
    duration,
    buffered,
    volume,
    muted,
    isFullscreen,
    buffering,
    videoError,
    preparingStream,
  } = media;

  /* ---- Quality selector (from the parsed HLS renditions) ---- */
  const [qualityLevels, setQualityLevels] = useState<QualityOption[]>([]);
  const [activeQuality, setActiveQuality] = useState(AUTO_QUALITY_ID);
  /** False when playback isn't hls.js-driven (direct, or Safari's native HLS)
   *  — the quality tab disables the ladder then instead of showing controls
   *  that can't act. Set by the attach effect when the playback path decides. */
  const [qualityControllable, setQualityControllable] = useState(false);

  /* ---- UI state ---- */
  const [offline, setOffline] = useState(false);
  const [resumeOpen, setResumeOpen] = useState(false);
  /** The position the resume dialog offers — from a continue-watching launch
   *  hint or the playback-state fetch; `null` = nothing to resume. */
  const [resumePosition, setResumePosition] = useState<number | null>(null);
  /** Whether a remux session is still growing (Direct Stream, WI-5 v2).
   *  False for direct/HLS and for finalized/cache-hit remux — it gates the
   *  seek bar (seeking needs the finalized file). */
  const [remuxFinalized, setRemuxFinalized] = useState(false);
  /** Monotonic bump on each real growing → finalized transition — re-runs the
   *  attach effect so the src is re-pointed at the finalized file. Kept
   *  separate from `remuxFinalized`: a cache-hit play finalizes too, and its
   *  src is already correct (no reload blip). */
  const [remuxFinalizeTick, setRemuxFinalizeTick] = useState(0);

  /* ---- Sub-hooks: chrome overlay UI, subtitles, position persistence,
     media wiring and playback attach (ADR-033 — one concern per module). ---- */
  const {
    idle,
    settingsOpen,
    settingsTab,
    nextUpVisible,
    autoplayNext,
    setSettingsOpen,
    setSettingsTab,
    setNextUpVisible,
    setAutoplayNext,
    openSettings,
    openSubtitles,
    closeSettings,
    poke,
  } = useChromeState();
  const { subtitle, subtitleOffset, subtitleStyle, setSubtitle, setSubtitleOffset, setSubtitleStyle } =
    useSubtitleState(activeItemId, subtitleTracks);

  /* ---- End the server-side session when the player is closed. The server
     keeps transcoding (and holding a transcode slot) until the session is
     explicitly ended, so an abandoned player would block playback for other
     clients. `endSession` fires on session replacement (re-mint / new item),
     provider unmount (refresh/close, where React cleanup does not run), and
     explicit close. ---- */
  const endSession = useCallback(() => {
    if (!hlsSession) return;
    void client.streaming.hls.deleteById
      .delete(hlsSession.session_id, { keepalive: true })
      .catch(() => {
        // Session already ended server-side — nothing to do.
      });
  }, [hlsSession]);

  const { persistNow } = usePositionPersistence({
    videoRef,
    liveRef,
    positionRef,
    totalDurationRef,
    wasPlayingRef,
    unmountRef,
    savePosition,
    queryClient,
    // Any open item gets the pagehide save — direct mode included (no HLS
    // session to end; `endSession` no-ops there).
    itemActive: activeItemId.length > 0,
    endSession,
    playing,
  });

  // Latest-value ref written during render (same pattern as the refs synced
  // in the render-pass effect above): the handlers read it without
  // re-subscribing to `endSession`'s identity.
  endSessionRef.current = endSession;

  // When the session changes (re-mint at a new start, or a new item), the
  // previous session's cleanup ends it. Closing the provider also ends it.
  useEffect(() => {
    if (!hlsSession) return;
    return () => endSession();
  }, [hlsSession, endSession]);

  /* ---- Reset per item (navigating /player/A → /player/B keeps the same
     provider instance — stale media state must not leak across items). ---- */
  useEffect(() => {
    autoPlayRef.current = false;
    playingRef.current = false;
    wasPlayingRef.current = false;
    positionRef.current = 0;
    recoveriesRef.current = 0;
    pendingSeekRef.current = null;
    manualLevelRef.current = null;
    totalDurationRef.current = 0;
    liveRef.current = { ...BASE_LIVE, itemId: activeItemId };
    setMode(null);
    setStartSeconds(null);
    setRemuxFinalized(false);
    setRemuxFinalizeTick(0);
    remuxFinalizedRef.current = false;
    dispatch({ type: "reset" });
    setQualityLevels([]);
    setActiveQuality(AUTO_QUALITY_ID);
    setQualityControllable(false);
    setNextUpVisible(false);
    setResumeOpen(false);
    setResumePosition(null);
  }, [activeItemId, setNextUpVisible]);

  /* ---- Playback-mode decision: direct play when the browser supports the
     source's container+codecs, HLS (transcode) otherwise. Under the hood —
     users never see it. Fall back to HLS when probing fails. ---- */
  useEffect(() => {
    if (!activeItemId || mode !== null) return;
    if (technicalInfoError) {
      setMode("hls");
      return;
    }
    const summary = technicalInfo?.summary ?? null;
    if (summary === null) return; // probe still running
    setMode(decidePlaybackMode(videoRef.current, summary));
  }, [activeItemId, mode, technicalInfo, technicalInfoError]);

  /* ---- Resume decision: show the dialog before any playback starts, so the
     server transcodes the right part from the start (or the direct-play
     element seeks straight to it). A continue-watching launch carries the
     position already — prefer it over the separate state fetch, which can
     disagree with the list (stale cache / row just re-written). The dialog
     waits for the playback mode too: the resume seek target depends on it
     (direct = content position, anchored remux/HLS = window start). ---- */
  useEffect(() => {
    if (!activeItemId || startSeconds !== null) return;
    if (mode === null) return;
    if (itemLoading || playbackStateLoading) return;
    const launch = takePlaybackLaunch(activeItemId);
    if (launch && launch.positionSeconds > 0) {
      setResumePosition(launch.positionSeconds);
      setResumeOpen(true);
      return;
    }
    if (isResumable(playbackState ?? null)) {
      setResumePosition(playbackState?.position_seconds ?? 0);
      setResumeOpen(true);
      return;
    }
    setResumePosition(null);
    autoPlayRef.current = true;
    setStartSeconds(0);
  }, [activeItemId, startSeconds, mode, itemLoading, playbackStateLoading, playbackState]);

  const hlsUrl = hlsSession?.master_playlist_url ?? null;
  const isHlsReady = Boolean(hlsUrl);
  const shouldOfferResume = resumePosition != null;

  /* ---- Quality list: seed it from the session's active tiers the moment
     the session exists — hls.js only reports parsed levels once the master
     playlist loads (a second or two later). The ladder order matches the
     master variant order, so option ids line up with hls.js level indices. */
  useEffect(() => {
    if (!hlsSession) return;
    setQualityLevels(qualityOptionsFromTiers(hlsSession.active_tiers));
  }, [hlsSession]);

  /* ---- The seek-bar/timer total is the probed duration from the session
     response (never the growing transcode window). Without this the total
     stays 0 and the seek bar is inert (`total <= 0` disables its handlers).
     Direct play has no session: onDurationChange supplies the real total.
     When the session can't report one (item not probed server-side, or the
     response raced the probe), fall back to the technical summary the player
     already fetched — without a total, every position save is skipped and
     the item never reaches continue watching. ---- */
  useEffect(() => {
    const total = hlsSession?.duration_seconds;
    if (total != null && total > 0) {
      totalDurationRef.current = total;
      dispatch({ type: "duration", duration: total });
      return;
    }
    const probed = technicalInfo?.summary?.duration_seconds;
    if (probed != null && probed > 0) {
      totalDurationRef.current = probed;
      dispatch({ type: "duration", duration: probed });
    }
  }, [hlsSession, technicalInfo]);

  /* ---- Remux finalize (WI-5 v2): a growing remux plays immediately; once
     the background job finishes, the server flips the same URL to Range
     serving. A cache-hit play finalizes on the first poll (seeking is
     re-enabled, no reload needed); a real growing → finalized transition also
     re-points the video at the finalized file, restoring the media position
     through the pendingSeek machinery. ---- */
  useRemuxFinalizePoll({
    active: mode === "remux" && !remuxFinalized,
    itemId: activeItemId,
    summary: technicalInfo?.summary ?? null,
    startSeconds,
    onFinalize: (wasGrowing) => {
      setRemuxFinalized(true);
      if (!wasGrowing) return; // cache-hit: the src is already the finalized file
      // The swap reloads the src: park the current media position and the
      // playing state — onCanPlay restores both (the anchored file has the
      // same media↔content mapping, so the same media time = the same spot).
      pendingSeekRef.current = positionRef.current;
      autoPlayRef.current = playingRef.current;
      setRemuxFinalizeTick((tick) => tick + 1);
    },
  });

  /* ---- Playback attach: direct play (native element + server Range
     streaming) or HLS (lazy transcode). Only runs once the resume choice has
     been made (startSeconds != null) and the mode is decided. ---- */
  usePlaybackAttach({
    videoRef,
    hlsRef,
    activeItemId,
    mode,
    startSeconds,
    hlsUrl,
    sessionId: hlsSession?.session_id,
    summary: technicalInfo?.summary ?? null,
    tiers: hlsSession?.active_tiers,
    manualLevelRef,
    recoveriesRef,
    autoPlayRef,
    dispatch,
    setQualityLevels,
    setQualityControllable,
    remuxFinalizeTick,
    remuxFinalizedRef,
  });

  /* ---- Keep the session dir warm while the page is open (also in the
     mini-player). The server kills a transcode whose session dir goes idle;
     a paused player stops requesting segments once its buffer is full, so a
     periodic HEAD keeps the session alive. HLS mode only. During ACTIVE
     playback hls.js polls playlists itself (touching the session dir
     server-side), so the keepalive is redundant then (sonic L17). ---- */
  useEffect(() => {
    if (!hlsUrl) return;
    const interval = setInterval(() => {
      if (playingRef.current) return; // hls.js playlist polls keep it warm
      // Warm the session dir server-side through the generated client
      // (ADR-044). The body is irrelevant — the request itself refreshes the
      // session's idle timer.
      const session = hlsSessionRef.current;
      if (!session) return;
      void client.streaming.hls.path
        .get(session.sessionId, "master.m3u8", { cache: "no-store", parseAs: "text" })
        .catch(() => {
          // Session ended — nothing to keep alive.
        });
    }, SESSION_KEEPALIVE_MS);
    return () => clearInterval(interval);
  }, [hlsUrl]);

  /* ---- <video> event wiring: media events drive the playback state. The
     element only exists while an item is active, so the wiring re-runs per
     item; handlers read values from refs so they stay fresh. ---- */
  useVideoEvents({
    videoRef,
    activeItemId,
    persistPosition: savePosition.mutate,
    dispatch,
    volumeRef,
    mutedRef,
    positionRef,
    liveRef,
    totalDurationRef,
    modeRef,
    pendingSeekRef,
    autoPlayRef,
    setNextUpVisible,
  });

  /* ---- Real offline detection. ---- */
  useEffect(() => {
    const onOffline = () => setOffline(true);
    const onOnline = () => setOffline(false);
    window.addEventListener("offline", onOffline);
    window.addEventListener("online", onOnline);
    return () => {
      window.removeEventListener("offline", onOffline);
      window.removeEventListener("online", onOnline);
    };
  }, []);

  /* ---- Fullscreen tracking. ---- */
  useEffect(() => {
    const onChange = () => dispatch({ type: "fullscreen", isFullscreen: Boolean(document.fullscreenElement) });
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, [dispatch]);

  /* ---- Actions (wrapping the <video> + hls.js APIs, split by concern —
     ADR-033). ---- */
  const { togglePlay, seek, seekExact, seekBy, replay, forward, toggleFullscreen } = usePlayerTransport({
    videoRef,
    stageRef,
    liveRef,
    modeRef,
    endSessionRef,
    autoPlayRef,
    playingRef,
    pendingSeekRef,
    finalizedRef: remuxFinalizedRef,
    setStartSeconds,
    dispatch,
  });
  const { setVolume, toggleMute, changeVolume } = usePlayerVolume({
    videoRef,
    volumeRef,
    dispatch,
  });
  const { setQuality } = usePlayerQuality({
    hlsRef,
    hlsSessionRef,
    manualLevelRef,
    videoRef,
    setActiveQuality,
  });
  const { resumeFromPosition, dismissError, open, close, leave, enterMini, exitMini } = usePlayerSession({
    isMini,
    setIsMini,
    setActiveItemId,
    setSettingsOpen,
    setResumeOpen,
    setStartSeconds,
    dispatch,
    persistNow,
    endSessionRef,
    autoPlayRef,
    pendingSeekRef,
    mode,
    setMode,
    refetchHls,
  });

  /* ---- Keyboard shortcuts (design 07 P7.1) + Escape fallback. Active only
     while an item is open — with nothing playing, Space/arrows must scroll
     the page natively (the provider is mounted app-wide, ADR-049). ---- */
  usePlayerShortcuts(
    {
      togglePlay,
      seekBy,
      changeVolume,
      toggleMute,
      toggleFullscreen,
      togglePip: enterMini,
      closeOverlays: () => {
        if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
      },
      skip: () => skipActionRef.current?.(),
    },
    activeItemId.length > 0,
  );

  const loading =
    itemLoading ||
    hlsLoading ||
    (activeItemId.length > 0 && startSeconds === null && playbackStateLoading);
  const showChrome = !idle || !playing;

  // Direct play seeks natively — its "window" is the whole file, so the
  // buffered region always starts at 0; HLS and anchored remux (WI-5 v2)
  // windows start at the resume/far-seek target.
  const sessionStart = mode === "direct" ? 0 : (startSeconds ?? 0);

  /* ---- High-frequency playback telemetry in its own context (ADR-033):
     the ~4 Hz position ticks re-render only the seek bar and the subtitle
     layer, never the rest of the chrome. ---- */
  const positionValue = useMemo(
    () => ({
      position,
      buffered,
      duration,
      sessionStart,
      // The seek bar is inert while a remux grows — the file isn't seekable
      // until the background job finishes (WI-5 v2).
      seekingDisabled: mode === "remux" && !remuxFinalized,
    }),
    [position, buffered, duration, sessionStart, mode, remuxFinalized],
  );

  const value = useMemo<PlayerContextValue>(
    () => ({
      item: item ?? null,
      season: season ?? null,
      subtitleTracks: subtitleTracks ?? [],
      trickplay: trickplay ?? null,
      markers: markers ?? null,
      nextUp: nextUp ?? null,
      nextUpSeason: nextUpSeason ?? null,
      nextUpDurationMinutes,
      playbackState: playbackState ?? null,
      hlsError,
      shouldOfferResume,
      resumePosition,
      qualityLevels,
      activeQuality,
      qualityControllable,
      videoRef,
      stageRef,
      state: {
        playing,
        volume,
        muted,
        isFullscreen,
        buffering,
        preparingStream,
        offline,
        idle,
        videoError,
        settingsOpen,
        settingsTab,
        nextUpVisible,
        resumeOpen,
        autoplayNext,
        subtitle,
        subtitleOffset,
        subtitleStyle,
        loading,
        isHlsReady,
        isMini,
        mode,
      },
      derived: { showChrome },
      actions: {
        poke,
        togglePlay,
        seek,
        seekExact,
        seekBy,
        replay,
        forward,
        setVolume,
        changeVolume,
        toggleMute,
        toggleFullscreen,
        togglePip: enterMini,
        openSettings,
        openSubtitles,
        closeSettings,
        setSubtitle,
        setSubtitleOffset,
        setSubtitleStyle,
        setQuality,
        setSettingsOpen,
        setSettingsTab,
        setNextUpVisible,
        setAutoplayNext,
        setResumeOpen,
        resumeFromPosition,
        refetchHls: () => {
          void refetchHls();
        },
        dismissError,
        open,
        leave,
        closeMini: close,
        enterMini,
        exitMini,
      },
    }),
    [
      item, season, subtitleTracks, trickplay, nextUp, nextUpSeason, playbackState,
      nextUpDurationMinutes, markers,
      hlsError, shouldOfferResume, resumePosition, qualityLevels, activeQuality,
      qualityControllable,
      playing, volume, muted, isFullscreen,
      buffering, preparingStream, offline, idle, videoError, settingsOpen,
      settingsTab, nextUpVisible, resumeOpen, autoplayNext, subtitle,
      subtitleOffset, subtitleStyle, loading, isHlsReady, isMini, mode, showChrome, poke,
      togglePlay, seek, seekExact, seekBy, replay, forward, setVolume, changeVolume,
      toggleMute, toggleFullscreen, enterMini, openSettings, openSubtitles,
      closeSettings, setSubtitle, setSubtitleOffset, setSubtitleStyle, setQuality, setSettingsOpen,
      setSettingsTab, setNextUpVisible, setAutoplayNext, setResumeOpen,
      resumeFromPosition, refetchHls, dismissError, open, leave, close, exitMini,
    ],
  );

  /* ---- The effective subtitle track: the selection, or a forced track
     while subtitles are off (forced tracks display regardless). ---- */
  const effectiveSubtitleId =
    subtitle ??
    subtitleTracks?.find((track) => track.forced && isServableSubtitleFormat(track.format))?.id ??
    null;

  /* ---- The stage: video + chrome (page mode) or the mini-player card.
     Rendered at the auth-guard level so the element survives navigation. The
     settings drawer "pushes" by shrinking the stage's right edge; the drawer
     itself stays viewport-anchored (`fixed right-0`) so it sits in the
     vacated strip. `poke` lives here (not the chrome): the chrome root is
     pointer-transparent so clicks pass through to the video. ---- */
  return (
    <PlayerPositionContext.Provider value={positionValue}>
      <PlayerContext.Provider value={value}>
        {children}
        {activeItemId.length > 0 && (
          <div
            ref={stageRef}
            data-testid="player-stage"
            className={cn(
              "fixed bg-black transition-right duration-300",
              isMini
                ? "bottom-4 right-4 z-50 aspect-video w-mini-player max-w-mini-player overflow-hidden rounded-xl border border-outline-variant shadow-2xl"
                : settingsOpen
                  ? "inset-y-0 left-0 right-80 z-40"
                  : "inset-0 z-40",
            )}
            onMouseMove={poke}
            onMouseDown={poke}
            onKeyDown={poke}
          >
            <video
              ref={videoRef}
              data-testid="player-video"
              className="h-full w-full object-contain"
              playsInline
              onClick={togglePlay}
              onDoubleClick={toggleFullscreen}
            />
            <SubtitleLayer itemId={activeItemId} trackId={effectiveSubtitleId} offset={subtitleOffset} />
            {isMini ? <MiniPlayer /> : <PlayerShell />}
          </div>
        )}
      </PlayerContext.Provider>
    </PlayerPositionContext.Provider>
  );
}
