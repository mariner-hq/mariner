import { useCallback, useEffect, useRef, useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import Hls, { type Level } from "hls.js";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { waitForManifestReady } from "@/lib/hls-manifest";
import { itemKeys, playerKeys, showKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];
type SubtitleResponse = components["schemas"]["SubtitleResponse"];
type PlaybackStateResponse = components["schemas"]["PlaybackStateResponse"];

/** Seconds before the next-up card auto-plays. */
export const NEXT_UP_COUNTDOWN = 10;

/** The settings drawer's tabs — the subtitles affordance opens on its own tab. */
export type SettingsTab = "quality" | "audio" | "subtitles";

/** A selectable quality tier — "Auto" (-1) plus one entry per HLS rendition. */
export interface QualityOption {
  id: string;
  label: string;
  bitrate: string;
  description?: string;
}

/** The quality option id that maps to hls.js `currentLevel = -1` (auto). */
const AUTO_QUALITY_ID = "auto";

/** How often the playing position is persisted to the server. */
const POSITION_SAVE_INTERVAL_MS = 10_000;

/** Fatal hls.js errors get this many in-place recovery attempts before the
 *  failure overlay takes over. */
const MAX_FATAL_RECOVERIES = 2;

/** How often the player refreshes the session while the page is open, so the
 *  server's idle watchdog never kills a paused-but-active transcode. */
const SESSION_KEEPALIVE_MS = 30_000;

/* ------------------------------------------------------------------ */
/*  Internal data-fetching hooks                                       */
/* ------------------------------------------------------------------ */

function useHlsSession(itemId: string) {
  return useQuery({
    queryKey: playerKeys.hls(itemId),
    queryFn: async () => assertOk(await client.streaming.items.hls.get(itemId)),
    enabled: itemId.length > 0,
    // Sessions can expire server-side — reopening the player must re-mint one.
    staleTime: 0,
    retry: 1,
  });
}

function useSubtitleTracks(itemId: string) {
  return useQuery({
    queryKey: playerKeys.subtitles(itemId),
    queryFn: async () => assertOk(await client.subtitles.items.subtitles.get(itemId)),
    enabled: itemId.length > 0,
    // Tracks don't change mid-session; a 5-minute stale window is plenty.
    staleTime: 5 * 60_000,
  });
}

function useTrickplayManifest(itemId: string) {
  return useQuery({
    queryKey: playerKeys.trickplay(itemId),
    queryFn: async () => assertOk(await client.items.trickplay.get(itemId)),
    enabled: itemId.length > 0,
    // A 404 kicks off on-demand generation server-side — retry once, then give
    // up quietly (the seek preview simply hides; it's never an error state).
    staleTime: 5 * 60_000,
    retry: 1,
  });
}

function useNextUp(itemId: string) {
  return useQuery({
    queryKey: playerKeys.nextUp(itemId),
    queryFn: async () => {
      try {
        return assertOk(await client.playback.items.next_up.get(itemId));
      } catch {
        // 204 (no next episode) or 404 — the card simply doesn't render.
        return null;
      }
    },
    enabled: itemId.length > 0,
    staleTime: 60_000,
  });
}

function usePlaybackState(itemId: string) {
  return useQuery({
    queryKey: playerKeys.playbackState(itemId),
    queryFn: async () => {
      try {
        return assertOk(await client.playback.items.playback_state.get(itemId));
      } catch {
        // No saved row yet — nothing to resume from.
        return null;
      }
    },
    enabled: itemId.length > 0,
    staleTime: 0,
  });
}

/* ------------------------------------------------------------------ */
/*  Small pure helpers                                                 */
/* ------------------------------------------------------------------ */

/** Play a media element, tolerating environments without playback support
 *  (jsdom) and autoplay-policy rejections — the caller decides what failure
 *  means (usually: keep the play button visible). */
function attemptPlay(video: HTMLVideoElement): Promise<void> | undefined {
  try {
    return video.play();
  } catch {
    return undefined;
  }
}

/** One option per HLS rendition, prefixed by Auto. Labels come from the
 *  rendition's height when the playlist carries one. */
function qualityOptions(levels: Level[]): QualityOption[] {
  const options: QualityOption[] = [
    {
      id: AUTO_QUALITY_ID,
      label: strings.player.auto,
      description: strings.player.recommended,
      bitrate: "",
    },
  ];
  for (let i = 0; i < levels.length; i++) {
    const level = levels[i];
    const label = level.height > 0 ? `${level.height}p` : level.name || strings.player.auto;
    const bitrate = level.bitrate > 0 ? `${(level.bitrate / 1_000_000).toFixed(1)} Mbps` : "";
    options.push({ id: String(i), label, bitrate });
  }
  return options;
}

/** Human label for a subtitle track — language plus a forced marker. */
function subtitleLabel(sub: SubtitleResponse): string {
  const language = sub.language ? sub.language : strings.player.default;
  return sub.forced ? `${language} (${strings.player.forced})` : language;
}

/** The active subtitle id that must be `showing`: the selection, or a forced
 *  track while subtitles are off (forced tracks display regardless). */
function subtitleMode(trackEl: HTMLTrackElement, subtitle: string | null): "showing" | "hidden" {
  const forced = trackEl.dataset.forced === "1";
  if (subtitle !== null) return trackEl.dataset.trackId === subtitle ? "showing" : "hidden";
  return forced ? "showing" : "hidden";
}

/** Set a `<track>`'s visibility. The `track` property is guaranteed by the
 *  spec but missing in jsdom — reach it through an optional access so the
 *  player (and its tests) don't crash on environments that skip it. */
function setTrackMode(trackEl: HTMLTrackElement, mode: "showing" | "hidden"): void {
  const track = (trackEl as HTMLTrackElement & { track?: TextTrack }).track;
  if (track) track.mode = mode;
}

/** Whether a saved position is worth offering to resume from. The server
 *  already applies the 5% floor and marks ≥95% positions completed, so any
 *  in-progress position is meaningful — only guard the degenerate near-end
 *  case where the two disagree. */
function isResumable(state: PlaybackStateResponse, duration: number): boolean {
  if (state.completed || state.position_seconds <= 0) return false;
  return duration === 0 || state.position_seconds < duration;
}

/* ------------------------------------------------------------------ */
/*  Main hook                                                          */
/* ------------------------------------------------------------------ */

/**
 * The player's playback orchestrator (ADR-037/033): owns every data fetch,
 * the HLS.js lifecycle, the `<video>` event wiring, position persistence,
 * and the UI state the chrome components consume. The page stays a
 * presentational composition.
 *
 * `actions` and `derived` are referentially stable so memoized chrome leaves
 * only re-render when the values they actually consume change.
 */
export function usePlayer(itemId: string) {
  /* ---- Server data ---- */
  const { data: item, isLoading: itemLoading } = useQuery({
    queryKey: itemKeys.detail(itemId),
    queryFn: async () => assertOk(await client.items.getById.get(itemId)),
    enabled: itemId.length > 0,
  });

  const { data: hlsSession, isLoading: hlsLoading, isError: hlsError, refetch: refetchHls } = useHlsSession(itemId);
  const { data: subtitleTracks } = useSubtitleTracks(itemId);
  const { data: trickplay } = useTrickplayManifest(itemId);
  const { data: nextUp } = useNextUp(itemId);
  const { data: playbackState } = usePlaybackState(itemId);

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
      await client.playback.items.playback_state.put(itemId, {
        position_seconds: positionSeconds,
        duration_seconds: durationSeconds,
      });
    },
  });

  /* ---- Refs ---- */
  const videoRef = useRef<HTMLVideoElement>(null);
  const containerRef = useRef<HTMLDivElement>(null);
  const hlsRef = useRef<Hls | null>(null);

  // Latest-value refs so the (once-bound) media handlers and save intervals
  // never re-run on the values they read, and never close over a stale itemId.
  const liveRef = useRef({
    itemId,
    duration: 0,
    nextUp: null as ItemResponse | null,
  });

  const positionRef = useRef(0);
  const wasPlayingRef = useRef(false);
  const pendingSeekRef = useRef<number | null>(null);
  const recoveriesRef = useRef(0);
  const unmountRef = useRef({ itemId, duration: 0 });
  const volumeRef = useRef(70);

  // One per-render effect keeps every latest-value ref in sync.
  useEffect(() => {
    liveRef.current.itemId = itemId;
    liveRef.current.nextUp = nextUp ?? null;
    unmountRef.current = { itemId, duration: liveRef.current.duration };
  });

  /* ---- Playback state (driven by <video> events) ---- */
  const [playing, setPlaying] = useState(false);
  const [position, setPosition] = useState(0);
  const [duration, setDuration] = useState(0);
  const [buffered, setBuffered] = useState(0);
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
  const [idle, setIdle] = useState(true);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("quality");
  const [nextUpVisible, setNextUpVisible] = useState(false);
  const [resumeOpen, setResumeOpen] = useState(false);
  const [autoplayNext, setAutoplayNext] = useState(true);
  const [subtitle, setSubtitle] = useState<string | null>(null);

  /* ---- End the server-side session when the player is left. The server
     keeps transcoding (and holding the single transcode slot) until the
     session is explicitly ended, so an abandoned player would block the
     next playback attempt with a Busy 503. Fired on unmount (SPA
     navigation) and on pagehide (refresh/close, where React cleanup does
     not run); `keepalive` lets the request outlive the page teardown. ---- */
  const endSession = useCallback(() => {
    if (!hlsSession) return;
    void client.streaming.hls.deleteById
      .delete(hlsSession.session_id, { keepalive: true })
      .catch(() => {
        // Session already ended server-side — nothing to do.
      });
  }, [hlsSession]);

  useEffect(() => {
    if (!hlsSession) return;
    return () => endSession();
  }, [hlsSession, endSession]);

  useEffect(() => {
    if (!hlsSession) return;
    const onPageHide = () => endSession();
    window.addEventListener("pagehide", onPageHide);
    return () => window.removeEventListener("pagehide", onPageHide);
  }, [hlsSession, endSession]);

  /* ---- Reset per item (navigating /player/A → /player/B keeps the same
     component instance — stale media state must not leak across items). ---- */
  useEffect(() => {
    pendingSeekRef.current = null;
    recoveriesRef.current = 0;
    positionRef.current = 0;
    wasPlayingRef.current = false;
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
    setSubtitle(null);
  }, [itemId]);

  const hlsUrl = hlsSession?.master_playlist_url ?? null;
  const isHlsReady = Boolean(hlsUrl);
  const shouldOfferResume = isResumable(playbackState ?? EMPTY_STATE, duration);

  /* ---- HLS.js lifecycle: attach per session URL, recover from fatal
     errors, destroy on change/unmount. The server transcodes lazily, so
     the master playlist 404s until the first segment is encoded; hls.js
     never retries 4xx responses, so the player polls the playlist into
     existence before loading it. ---- */
  useEffect(() => {
    const video = videoRef.current;
    if (!video || !hlsUrl) return;

    // Aborts the readiness poll on unmount/session change; the poll promise
    // resolves after cleanup and must not touch state or the video element.
    const abort = new AbortController();
    let hls: Hls | null = null;
    let disposed = false;

    const startPlayback = () => {
      if (disposed) return;
      setPreparingStream(false);

      if (Hls.isSupported()) {
        hls = new Hls({
          manifestLoadingMaxRetry: 8,
          manifestLoadingRetryDelay: 1000,
          levelLoadingMaxRetry: 4,
          fragLoadingMaxRetry: 4,
          // Keep a back-buffer so scrubbing back doesn't refetch segments.
          backBufferLength: 60,
        });
        hlsRef.current = hls;

        hls.on(Hls.Events.LEVELS_UPDATED, (_event, data) => {
          setQualityLevels(qualityOptions(data.levels));
        });
        hls.on(Hls.Events.LEVEL_SWITCHED, (_event, data) => {
          setActiveQuality(data.level === -1 ? AUTO_QUALITY_ID : String(data.level));
        });
        hls.on(Hls.Events.ERROR, (_event, data) => {
          if (!data.fatal) return;
          const recoverable =
            data.type === Hls.ErrorTypes.NETWORK_ERROR || data.type === Hls.ErrorTypes.MEDIA_ERROR;
          if (recoverable && recoveriesRef.current < MAX_FATAL_RECOVERIES) {
            recoveriesRef.current += 1;
            if (data.type === Hls.ErrorTypes.MEDIA_ERROR) hls?.recoverMediaError();
            hls?.startLoad();
            return;
          }
          setVideoError(strings.player.streamError);
          setBuffering(false);
        });

        hls.loadSource(hlsUrl);
        hls.attachMedia(video);
      } else if (video.canPlayType("application/vnd.apple.mpegurl") !== "") {
        // Safari's native HLS — no hls.js needed.
        video.src = hlsUrl;
      } else {
        setVideoError(strings.player.streamError);
        setBuffering(false);
      }
    };

    setPreparingStream(true);
    void waitForManifestReady(hlsUrl, { signal: abort.signal }).then((ready) => {
      if (disposed) return;
      if (!ready) {
        setPreparingStream(false);
        setVideoError(strings.player.streamTimeout);
        setBuffering(false);
        return;
      }
      startPlayback();
    });

    return () => {
      disposed = true;
      abort.abort();
      if (hls) {
        hls.off(Hls.Events.LEVELS_UPDATED);
        hls.off(Hls.Events.LEVEL_SWITCHED);
        hls.off(Hls.Events.ERROR);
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
  }, [hlsUrl]);

  /* ---- Keep the session dir warm while the page is open. The server kills
     a transcode whose session dir goes idle (abandoned tab / dead client);
     a paused player stops requesting segments once its buffer is full, so a
     periodic HEAD keeps the session alive until the user leaves the page.
     Requests for a session that already ended quietly no-op. ---- */
  useEffect(() => {
    if (!hlsUrl) return;
    const interval = setInterval(() => {
      void fetch(hlsUrl, { method: "HEAD", cache: "no-store" }).catch(() => {
        // Session ended — nothing to keep alive.
      });
    }, SESSION_KEEPALIVE_MS);
    return () => clearInterval(interval);
  }, [hlsUrl]);

  /* ---- <video> event wiring (bound once — the element is always rendered;
     values it reads come from liveRef so the handlers stay fresh). ---- */
  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;

    video.volume = volume / 100;
    video.muted = muted;

    const onPlay = () => setPlaying(true);
    const onPause = () => setPlaying(false);
    const onTimeUpdate = () => {
      positionRef.current = video.currentTime;
      setPosition(video.currentTime);
    };
    const onDurationChange = () => {
      const d = video.duration;
      if (Number.isFinite(d) && d > 0) {
        liveRef.current.duration = d;
        setDuration(d);
      }
    };
    const onProgress = () => {
      if (video.buffered.length > 0) setBuffered(video.buffered.end(video.buffered.length - 1));
    };
    const onWaiting = () => setBuffering(true);
    const onSeeked = () => setBuffering(false);
    const onCanPlay = () => {
      setBuffering(false);
      // Apply a pending resume seek now that the media can actually seek.
      if (pendingSeekRef.current != null) {
        video.currentTime = pendingSeekRef.current;
        pendingSeekRef.current = null;
      }
    };
    const onPlaying = () => setBuffering(false);
    const onVolumeChange = () => {
      setVolumeState(Math.round(video.volume * 100));
      setMutedState(video.muted);
    };
    const onEnded = () => {
      setPlaying(false);
      // Save the end position so the server marks the item completed.
      if (liveRef.current.duration > 0) {
        savePosition.mutate({
          positionSeconds: video.currentTime || liveRef.current.duration,
          durationSeconds: liveRef.current.duration,
        });
      }
      setNextUpVisible(Boolean(liveRef.current.nextUp));
    };
    const onError = () => {
      setVideoError(strings.player.streamError);
      setBuffering(false);
    };

    video.addEventListener("play", onPlay);
    video.addEventListener("pause", onPause);
    video.addEventListener("timeupdate", onTimeUpdate);
    video.addEventListener("durationchange", onDurationChange);
    video.addEventListener("progress", onProgress);
    video.addEventListener("waiting", onWaiting);
    video.addEventListener("seeked", onSeeked);
    video.addEventListener("canplay", onCanPlay);
    video.addEventListener("playing", onPlaying);
    video.addEventListener("volumechange", onVolumeChange);
    video.addEventListener("ended", onEnded);
    video.addEventListener("error", onError);

    return () => {
      video.removeEventListener("play", onPlay);
      video.removeEventListener("pause", onPause);
      video.removeEventListener("timeupdate", onTimeUpdate);
      video.removeEventListener("durationchange", onDurationChange);
      video.removeEventListener("progress", onProgress);
      video.removeEventListener("waiting", onWaiting);
      video.removeEventListener("seeked", onSeeked);
      video.removeEventListener("canplay", onCanPlay);
      video.removeEventListener("playing", onPlaying);
      video.removeEventListener("volumechange", onVolumeChange);
      video.removeEventListener("ended", onEnded);
      video.removeEventListener("error", onError);
    };
    // The element is always rendered; bound once.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /* ---- Auto-select the default subtitle track once tracks arrive. ---- */
  useEffect(() => {
    if (subtitle !== null) return;
    const defaultTrack = subtitleTracks?.find((track) => track.is_default);
    if (defaultTrack) setSubtitle(defaultTrack.id);
  }, [subtitleTracks, subtitle]);

  /* ---- Subtitle <track> elements: one per servable track, re-created
     whenever the track list or the item changes. Image-based formats
     (hdmv_pgs_subtitle) can't be converted to WebVTT and are skipped. ---- */
  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    for (const el of Array.from(video.querySelectorAll("track"))) el.remove();
    for (const sub of subtitleTracks ?? []) {
      if (sub.format === "hdmv_pgs_subtitle") continue;
      const trackEl = document.createElement("track");
      trackEl.kind = "subtitles";
      trackEl.label = subtitleLabel(sub);
      trackEl.srclang = sub.language ?? "";
      trackEl.src = `/api/v1/items/${itemId}/subtitles/${sub.id}`;
      trackEl.dataset.trackId = sub.id;
      trackEl.dataset.forced = sub.forced ? "1" : "0";
      video.appendChild(trackEl);
    }
  }, [subtitleTracks, itemId]);

  /* ---- Activate the selected subtitle (forced tracks stay visible when
     subtitles are off, per the SubtitleResponse contract). ---- */
  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    for (const trackEl of Array.from(video.querySelectorAll<HTMLTrackElement>("track"))) {
      setTrackMode(trackEl, subtitleMode(trackEl, subtitle));
    }
  }, [subtitle]);

  /* ---- Chrome auto-hide after 2.5s idle (design 07 main controls). ---- */
  const poke = useCallback(() => setIdle(false), []);
  useEffect(() => {
    if (idle) return;
    const timeout = setTimeout(() => setIdle(true), 2_500);
    return () => clearTimeout(timeout);
  }, [idle]);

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

  /* ---- Resume: park the video at the saved position behind the dialog, or
     start from the beginning when there's nothing to resume. The playback-
     state query resolves before the first frame can possibly be ready, so
     this effect is the single owner of startup. ---- */
  useEffect(() => {
    const video = videoRef.current;
    if (!video || !isHlsReady) return;
    if (playbackState && shouldOfferResume) {
      pendingSeekRef.current = playbackState.position_seconds;
      setResumeOpen(true);
      return;
    }
    void attemptPlay(video)?.catch(() => {
      // Autoplay blocked (or not ready yet) — the play button stays visible.
    });
  }, [isHlsReady, playbackState, shouldOfferResume]);

  /* ---- Persist position every 10s while playing. ---- */
  useEffect(() => {
    if (!playing || liveRef.current.duration === 0) return;
    const interval = setInterval(() => {
      savePosition.mutate({
        positionSeconds: positionRef.current,
        durationSeconds: liveRef.current.duration,
      });
    }, POSITION_SAVE_INTERVAL_MS);
    return () => clearInterval(interval);
  }, [playing, savePosition]);

  /* ---- Persist on pause / ended (playing → paused transition only). ---- */
  useEffect(() => {
    if (wasPlayingRef.current && !playing && positionRef.current > 0 && liveRef.current.duration > 0) {
      savePosition.mutate({
        positionSeconds: positionRef.current,
        durationSeconds: liveRef.current.duration,
      });
    }
    wasPlayingRef.current = playing;
  }, [playing, savePosition]);

  /* ---- Persist on unmount (fire-and-forget — cleanup can't await). The
     values are read from the captured element/refs inside the cleanup so the
     latest duration is used, not the mount-time one. ---- */
  useEffect(() => {
    const video = videoRef.current;
    return () => {
      const { itemId: id, duration: dur } = unmountRef.current;
      const pos = video?.currentTime ?? positionRef.current;
      if (pos > 0 && dur > 0) {
        void client.playback.items.playback_state
          .put(id, { position_seconds: pos, duration_seconds: dur })
          .catch(() => {
            // Position lost for this session — acceptable for v1.
          });
      }
    };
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

  const seek = useCallback(
    (seconds: number) => {
      const video = videoRef.current;
      if (!video) return;
      const target = Math.max(0, Math.min(seconds, duration || seconds));
      try {
        video.currentTime = target;
      } catch {
        // Setting currentTime before metadata loads is a no-op in some engines.
      }
    },
    [duration],
  );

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
    const element = containerRef.current;
    if (!element) return;
    if (document.fullscreenElement) {
      void document.exitFullscreen().catch(() => {});
    } else {
      void element.requestFullscreen().catch(() => {});
    }
  }, []);

  const togglePip = useCallback(() => {
    const video = videoRef.current;
    if (!video) return;
    if (document.pictureInPictureElement === video) {
      void document.exitPictureInPicture().catch(() => {});
    } else if (document.pictureInPictureEnabled) {
      void video.requestPictureInPicture().catch(() => {});
    }
  }, []);

  const seekBy = useCallback(
    (delta: number) => {
      const video = videoRef.current;
      if (!video) return;
      try {
        video.currentTime = Math.max(0, Math.min(duration || video.currentTime, video.currentTime + delta));
      } catch {
        // Pre-metadata seek — nothing to do.
      }
    },
    [duration],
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

  /* Chrome toggles — stable no-arg wrappers so memoized children can pass
     them without recreating closures on every render. */
  const openSettings = useCallback(() => {
    setSettingsTab("quality");
    setSettingsOpen(true);
  }, []);
  const openSubtitles = useCallback(() => {
    setSettingsTab("subtitles");
    setSettingsOpen(true);
  }, []);
  const closeSettings = useCallback(() => setSettingsOpen(false), []);

  /* Resume dialog: seek + play from the chosen position. */
  const resumeFromPosition = useCallback((fromSeconds: number) => {
    setResumeOpen(false);
    const video = videoRef.current;
    if (!video) return;
    try {
      video.currentTime = fromSeconds;
    } catch {
      // Pre-metadata seek — the browser clamps on load.
    }
    void attemptPlay(video)?.catch(() => {});
  }, []);

  const setQuality = useCallback((id: string) => {
    const hls = hlsRef.current;
    if (!hls) return;
    hls.currentLevel = id === AUTO_QUALITY_ID ? -1 : Number(id);
  }, []);

  /* Retry after a failure: mint a fresh HLS session (new session id → new
     master URL → the attach effect re-runs) and clear the error. */
  const dismissError = useCallback(() => {
    setVideoError(null);
    setBuffering(true);
    void refetchHls();
  }, [refetchHls]);

  const loading = itemLoading || hlsLoading;
  const showChrome = !idle || !playing;

  return {
    /* Data */
    item: item ?? null,
    season: season ?? null,
    hlsUrl,
    hlsError,
    subtitleTracks: subtitleTracks ?? [],
    trickplay: trickplay ?? null,
    nextUp: nextUp ?? null,
    nextUpSeason: nextUpSeason ?? null,
    playbackState: playbackState ?? null,
    shouldOfferResume,
    qualityLevels,
    activeQuality,
    videoRef,
    containerRef,

    /* State */
    state: {
      playing,
      position,
      duration,
      buffered,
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
      loading,
      isHlsReady,
    },

    /* Derived */
    derived: {
      showChrome,
    },

    /* Actions */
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
      togglePip,
      openSettings,
      openSubtitles,
      closeSettings,
      setSubtitle,
      setQuality,
      setSettingsOpen,
      setSettingsTab,
      setNextUpVisible,
      setAutoplayNext,
      setResumeOpen,
      resumeFromPosition,
      refetchHls,
      dismissError,
    },
  };
}

/** Empty playback state used only to keep `isResumable` total — a real row is
 *  never equal to it. */
const EMPTY_STATE: PlaybackStateResponse = {
  media_item_id: "",
  position_seconds: 0,
  duration_seconds: 0,
  completed: false,
  updated_at: 0,
};
