import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocation, useNavigate } from "@tanstack/react-router";
import type HlsType from "hls.js";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { canDirectPlay } from "@/lib/direct-play";
import {
  QUALITY_SWITCH_LOOKAHEAD_S,
  QUALITY_SWITCH_POLL_MS,
  QUALITY_SWITCH_WAIT_MS,
  SEEK_EDGE_SLACK_S,
  SESSION_KEEPALIVE_MS,
} from "@/lib/player-constants";
import { attemptPlay, BASE_LIVE, isResumable, type LiveState } from "@/lib/player-utils";
import { takePlaybackLaunch } from "@/lib/playback-launch";
import { qualityOptionsFromTiers } from "@/lib/quality-options";
import { itemKeys, showKeys } from "@/lib/query-keys";
import { cn } from "@/lib/utils";
import { useChromeState } from "@/hooks/use-chrome-state";
import {
  AUTO_QUALITY_ID,
  PlayerContext,
  PlayerPositionContext,
  type PlayerContextValue,
  type QualityOption,
} from "@/hooks/use-player";
import {
  useHlsSession,
  useNextUp,
  usePlaybackState,
  useSubtitleTracks,
  useTrickplayManifest,
} from "@/hooks/use-player-data";
import { usePlayerShortcuts } from "@/hooks/use-player-shortcuts";
import { useTechnicalInfo } from "@/hooks/use-items";
import { usePlaybackAttach } from "@/hooks/use-playback-attach";
import { usePositionPersistence } from "@/hooks/use-position-persistence";
import { useSubtitleState } from "@/hooks/use-subtitle-state";
import { useVideoEvents } from "@/hooks/use-video-events";
import { MiniPlayer } from "@/pages/player/MiniPlayer";
import { PlayerShell } from "@/pages/player/PlayerShell";
import { SubtitleLayer } from "@/pages/player/SubtitleLayer";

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
  /* ---- Active item (set by the player page's `open`). ---- */
  const location = useLocation();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [activeItemId, setActiveItemId] = useState("");
  /** The session's start offset in content seconds; `null` = not decided yet
   *  (the resume dialog is still up, no playback has been started). */
  const [startSeconds, setStartSeconds] = useState<number | null>(null);
  const [isMini, setIsMini] = useState(false);
  /** How this item plays: decided from the browser's codec support. */
  const [mode, setMode] = useState<"direct" | "hls" | null>(null);

  /* ---- Server data ---- */
  const { data: item, isLoading: itemLoading } = useQuery({
    queryKey: itemKeys.detail(activeItemId),
    queryFn: async () => assertOk(await client.items.getById.get(activeItemId)),
    enabled: activeItemId.length > 0,
  });
  const {
    data: technicalInfo,
    isError: technicalInfoError,
  } = useTechnicalInfo(activeItemId);
  const {
    data: hlsSession,
    isLoading: hlsLoading,
    isError: hlsError,
    refetch: refetchHls,
  } = useHlsSession(activeItemId, startSeconds, mode);
  const { data: subtitleTracks } = useSubtitleTracks(activeItemId);
  const { data: trickplay } = useTrickplayManifest(activeItemId);
  const { data: nextUp } = useNextUp(activeItemId);
  // The up-next card's runtime comes from the probe, not the metadata value
  // (the app-wide rule) — fetched by the provider (ADR-034: chrome receives
  // data via the context, it doesn't fetch it itself).
  const { data: nextUpTechnical } = useTechnicalInfo(nextUp?.id ?? "");
  const nextUpDurationMinutes =
    nextUpTechnical?.summary?.duration_seconds != null
      ? Math.round(nextUpTechnical.summary.duration_seconds / 60)
      : undefined;
  const { data: playbackState, isLoading: playbackStateLoading } = usePlaybackState(activeItemId);

  // Season number for the current item's episode label (TV only). The item
  // response carries season_id, never the number — one cached fetch.
  const seasonId = item?.season_id ?? "";
  const { data: season } = useQuery({
    queryKey: showKeys.seasonDetail(seasonId),
    queryFn: async () => assertOk(await client.shows.seasons.getById.get(seasonId)),
    enabled: seasonId.length > 0,
  });

  const nextUpSeasonId = nextUp?.season_id ?? "";
  const { data: nextUpSeason } = useQuery({
    queryKey: showKeys.seasonDetail(nextUpSeasonId),
    queryFn: async () => assertOk(await client.shows.seasons.getById.get(nextUpSeasonId)),
    enabled: nextUpSeasonId.length > 0,
  });

  const savePosition = useMutation({
    mutationFn: async ({ positionSeconds, durationSeconds }: { positionSeconds: number; durationSeconds: number }) => {
      await client.playback.items.playback_state.put(activeItemId, {
        position_seconds: positionSeconds,
        duration_seconds: durationSeconds,
      });
    },
  });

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
  const modeRef = useRef<"direct" | "hls" | null>(null);

  // Keep the latest-value snapshot in sync every render.
  useEffect(() => {
    playingRef.current = playing;
    modeRef.current = mode;
    hlsSessionRef.current = hlsSession
      ? { sessionId: hlsSession.session_id, tiers: hlsSession.active_tiers }
      : null;
    // The content-time offset only applies to HLS session windows (media
    // time is relative to the window start). Direct play seeks natively —
    // media time IS content time — so the offset is always 0 there;
    // otherwise a direct resume at 754s would double-count every position
    // and inflate the duration by the resume offset.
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
  });

  /* ---- Playback state (driven by <video> events) ---- */
  const [playing, setPlaying] = useState(false);
  const [position, setPosition] = useState(0); // content time
  const [duration, setDuration] = useState(0); // content time (probed total)
  const [buffered, setBuffered] = useState(0); // content time
  const [volume, setVolumeState] = useState(70);
  const [muted, setMutedState] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [buffering, setBuffering] = useState(true);
  const [videoError, setVideoError] = useState<string | null>(null);
  // True while the master playlist is being polled into existence (the
  // server transcodes lazily; a slow software transcode takes seconds).
  const [preparingStream, setPreparingStream] = useState(false);

  /* ---- Quality selector (from the parsed HLS renditions) ---- */
  const [qualityLevels, setQualityLevels] = useState<QualityOption[]>([]);
  const [activeQuality, setActiveQuality] = useState(AUTO_QUALITY_ID);

  /* ---- UI state ---- */
  const [offline, setOffline] = useState(false);
  const [resumeOpen, setResumeOpen] = useState(false);
  /** The position the resume dialog offers — from a continue-watching launch
   *  hint or the playback-state fetch; `null` = nothing to resume. */
  const [resumePosition, setResumePosition] = useState<number | null>(null);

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
    sessionActive: Boolean(hlsSession),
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
    setPlaying(false);
    setPosition(0);
    setDuration(0);
    setBuffered(0);
    setBuffering(true);
    setVideoError(null);
    setPreparingStream(false);
    setQualityLevels([]);
    setActiveQuality(AUTO_QUALITY_ID);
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
    setMode(canDirectPlay(videoRef.current, summary) ? "direct" : "hls");
  }, [activeItemId, mode, technicalInfo, technicalInfoError]);

  /* ---- Resume decision: show the dialog before any playback starts, so the
     server transcodes the right part from the start (or the direct-play
     element seeks straight to it). A continue-watching launch carries the
     position already — prefer it over the separate state fetch, which can
     disagree with the list (stale cache / row just re-written). ---- */
  useEffect(() => {
    if (!activeItemId || startSeconds !== null) return;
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
  }, [activeItemId, startSeconds, itemLoading, playbackStateLoading, playbackState]);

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
      setDuration(total);
      return;
    }
    const probed = technicalInfo?.summary?.duration_seconds;
    if (probed != null && probed > 0) {
      totalDurationRef.current = probed;
      setDuration(probed);
    }
  }, [hlsSession, technicalInfo]);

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
    manualLevelRef,
    recoveriesRef,
    autoPlayRef,
    setPreparingStream,
    setVideoError,
    setBuffering,
    setQualityLevels,
  });

  /* ---- Keep the session dir warm while the page is open (also in the
     mini-player). The server kills a transcode whose session dir goes idle;
     a paused player stops requesting segments once its buffer is full, so a
     periodic HEAD keeps the session alive. HLS mode only. ---- */
  useEffect(() => {
    if (!hlsUrl) return;
    const interval = setInterval(() => {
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
    volumeRef,
    mutedRef,
    positionRef,
    liveRef,
    totalDurationRef,
    modeRef,
    pendingSeekRef,
    autoPlayRef,
    setPlaying,
    setPosition,
    setDuration,
    setBuffered,
    setBuffering,
    setVolumeState,
    setMutedState,
    setNextUpVisible,
    setVideoError,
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
    const onChange = () => setIsFullscreen(Boolean(document.fullscreenElement));
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, []);

  /* ---- Actions (wrapping the <video> + hls.js APIs). ---- */
  const togglePlay = useCallback(() => {
    const video = videoRef.current;
    if (!video) return;
    if (video.paused) {
      void attemptPlay(video)?.catch(() => {});
    } else {
      try {
        video.pause();
      } catch {
        // jsdom's media element has no pause() implementation.
      }
    }
  }, []);

  const seek = useCallback((contentSeconds: number) => {
    const video = videoRef.current;
    const { startSeconds: start, totalDuration: total, mediaWindowEnd } = liveRef.current;
    const target = Math.max(0, Math.min(contentSeconds, total || contentSeconds));
    const mediaTarget = target - start;

    // Direct play seeks natively — the whole file is on the server.
    if (modeRef.current === "direct") {
      if (!video) return;
      try {
        video.currentTime = Math.max(0, mediaTarget);
      } catch {
        // Pre-metadata seek — nothing to do.
      }
      return;
    }

    // HLS: the segment isn't available yet when the target is before the
    // session window (the transcode never emitted those segments) or far
    // past the transcoded edge. Restart the session at the target so the
    // server fast-forwards the transcode there — the cheap, correct way to
    // seek anywhere in a lazily-transcoded stream.
    const edge = start + mediaWindowEnd;
    if (target < start || mediaTarget > edge + SEEK_EDGE_SLACK_S) {
      autoPlayRef.current = playingRef.current;
      endSessionRef.current();
      setPosition(target);
      setStartSeconds(target);
      return;
    }

    if (!video) return;
    try {
      video.currentTime = Math.max(0, mediaTarget);
    } catch {
      // Setting currentTime before metadata loads is a no-op in some engines.
    }
  }, []);

  const setVolume = useCallback((value: number) => {
    volumeRef.current = value;
    const video = videoRef.current;
    if (video) {
      video.volume = value / 100;
      video.muted = false;
    }
    setVolumeState(value);
    setMutedState(false);
  }, []);

  const toggleMute = useCallback(() => {
    const video = videoRef.current;
    if (video) video.muted = !video.muted;
    setMutedState((prev) => !prev);
  }, []);

  const toggleFullscreen = useCallback(() => {
    const element = stageRef.current;
    if (!element) return;
    if (document.fullscreenElement) {
      void document.exitFullscreen().catch(() => {});
    } else {
      void element.requestFullscreen().catch(() => {});
    }
  }, []);

  const seekBy = useCallback(
    (delta: number) => {
      const video = videoRef.current;
      const { startSeconds: start, totalDuration: total } = liveRef.current;
      const current = (video?.currentTime ?? 0) + start;
      // With no probed total yet, don't clamp (the window grows); with one,
      // keep the target inside the movie.
      const target = total > 0 ? Math.max(0, Math.min(total, current + delta)) : Math.max(0, current + delta);
      seek(target);
    },
    [seek],
  );

  const replay = useCallback(() => seekBy(-10), [seekBy]);
  const forward = useCallback(() => seekBy(10), [seekBy]);

  const changeVolume = useCallback((delta: number) => {
    const next = Math.max(0, Math.min(100, volumeRef.current + delta));
    volumeRef.current = next;
    const video = videoRef.current;
    if (video) {
      video.volume = next / 100;
      video.muted = false;
    }
    setVolumeState(next);
    setMutedState(false);
  }, []);

  /* Resume dialog: the choice decides where playback starts. Nothing is
     playing yet — nothing to park or rewind. Direct play parks the position
     to apply once metadata loads. */
  const resumeFromPosition = useCallback((fromSeconds: number) => {
    setResumeOpen(false);
    autoPlayRef.current = true;
    endSessionRef.current();
    pendingSeekRef.current = fromSeconds > 0 ? fromSeconds : null;
    setStartSeconds(Math.max(0, fromSeconds));
  }, []);

  /** Sum of a variant playlist's segment durations — the transcoded window's
   *  end in media-time seconds. The lazy transcode appends a segment only
   *  once it's fully written, so this is also "how far the tier is ready".
   *  Scans the string instead of splitting it — the poll runs every 500 ms
   *  during a quality switch. */
  const playlistWindowEndSeconds = useCallback((text: string): number => {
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
  }, []);

  /** Wait until the target tier has a segment covering the current position,
   *  then switch at the next fragment boundary. The current quality keeps
   *  playing the whole time — no buffer flush, no stall on the transcode.
   *  Gives up after the deadline and switches anyway, best effort (a brief
   *  stall beats an ignored manual choice). */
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
    [playlistWindowEndSeconds],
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
    [switchLevelWhenReady],
  );

  /* Retry after a failure: mint a fresh HLS session (new session id → new
     master URL → the attach effect re-runs) and clear the error. */
  const dismissError = useCallback(() => {
    setVideoError(null);
    setBuffering(true);
    void refetchHls();
  }, [refetchHls]);

  /* ---- Session lifecycle ---- */
  const open = useCallback((itemId: string) => {
    setIsMini(false);
    // Restoring the mini-player for the same item keeps the session; a
    // different item resets via the activeItemId effect.
    setActiveItemId((prev) => (prev === itemId ? prev : itemId));
  }, []);

  const close = useCallback(() => {
    persistNow();
    endSessionRef.current();
    setIsMini(false);
    setSettingsOpen(false);
    setResumeOpen(false);
    setActiveItemId("");
  }, [persistNow, setSettingsOpen]);

  const isMiniRef = useRef(false);
  isMiniRef.current = isMini;

  const leave = useCallback(() => {
    if (isMiniRef.current) return; // playback continues in the floating card
    close();
  }, [close]);

  const enterMini = useCallback(() => {
    // Native PiP and fullscreen can't combine — leave fullscreen first.
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
    setSettingsOpen(false);
    setIsMini(true);
    // The mini-player floats over the rest of the app — leave the player
    // page (PlayerPage's leave() sees the mini flag and keeps the session).
    if (location.pathname.startsWith("/player")) void navigate({ to: "/" });
  }, [location.pathname, navigate, setSettingsOpen]);

  const exitMini = useCallback(() => setIsMini(false), []);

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
    },
    activeItemId.length > 0,
  );

  const loading =
    itemLoading ||
    hlsLoading ||
    (activeItemId.length > 0 && startSeconds === null && playbackStateLoading);
  const showChrome = !idle || !playing;

  // Direct play seeks natively — its "window" is the whole file, so the
  // buffered region always starts at 0; HLS windows start at the resume/
  // far-seek target.
  const sessionStart = mode === "direct" ? 0 : (startSeconds ?? 0);

  /* ---- High-frequency playback telemetry in its own context (ADR-033):
     the ~4 Hz position ticks re-render only the seek bar and the subtitle
     layer, never the rest of the chrome. ---- */
  const positionValue = useMemo(
    () => ({ position, buffered, duration, sessionStart }),
    [position, buffered, duration, sessionStart],
  );

  const value = useMemo<PlayerContextValue>(
    () => ({
      item: item ?? null,
      season: season ?? null,
      subtitleTracks: subtitleTracks ?? [],
      trickplay: trickplay ?? null,
      nextUp: nextUp ?? null,
      nextUpSeason: nextUpSeason ?? null,
      nextUpDurationMinutes,
      playbackState: playbackState ?? null,
      hlsError,
      shouldOfferResume,
      resumePosition,
      qualityLevels,
      activeQuality,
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
      nextUpDurationMinutes,
      hlsError, shouldOfferResume, resumePosition, qualityLevels, activeQuality,
      playing, volume, muted, isFullscreen,
      buffering, preparingStream, offline, idle, videoError, settingsOpen,
      settingsTab, nextUpVisible, resumeOpen, autoplayNext, subtitle,
      subtitleOffset, subtitleStyle, loading, isHlsReady, isMini, mode, showChrome, poke,
      togglePlay, seek, seekBy, replay, forward, setVolume, changeVolume,
      toggleMute, toggleFullscreen, enterMini, openSettings, openSubtitles,
      closeSettings, setSubtitle, setSubtitleOffset, setSubtitleStyle, setQuality, setSettingsOpen,
      setSettingsTab, setNextUpVisible, setAutoplayNext, setResumeOpen,
      resumeFromPosition, refetchHls, dismissError, open, leave, close, exitMini,
    ],
  );

  /* ---- The effective subtitle track: the selection, or a forced track
     while subtitles are off (forced tracks display regardless). ---- */
  const effectiveSubtitleId =
    subtitle ?? subtitleTracks?.find((track) => track.forced)?.id ?? null;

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
