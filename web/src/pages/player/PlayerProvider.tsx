import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocation, useNavigate } from "@tanstack/react-router";
import type HlsType from "hls.js";
import type { Level } from "hls.js";
import { assertOk, isApiError } from "@/lib/api";
import { client } from "@/lib/client";
import { waitForManifestReady } from "@/lib/hls-manifest";
import { takePlaybackLaunch } from "@/lib/playback-launch";
import { itemKeys, playerKeys, showKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import {
  AUTO_QUALITY_ID,
  DEFAULT_SUBTITLE_STYLE,
  PlayerContext,
  type PlayerContextValue,
  type QualityOption,
  type SubtitleStyle,
} from "@/hooks/use-player";
import { usePlayerShortcuts } from "@/hooks/use-player-shortcuts";
import { useTechnicalInfo } from "@/hooks/use-items";
import { MiniPlayer } from "@/pages/player/MiniPlayer";
import { PlayerShell } from "@/pages/player/PlayerShell";
import { SubtitleLayer } from "@/pages/player/SubtitleLayer";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];
type PlaybackStateResponse = components["schemas"]["PlaybackStateResponse"];
type TechnicalSummary = components["schemas"]["TechnicalSummaryResponse"];

/** How often the playing position is persisted to the server. */
const POSITION_SAVE_INTERVAL_MS = 10_000;

/** Fatal hls.js errors get this many in-place recovery attempts before the
 *  failure overlay takes over. */
const MAX_FATAL_RECOVERIES = 2;

/** How often the player refreshes the session while the page is open, so the
 *  server's idle watchdog never kills a paused-but-active transcode. */
const SESSION_KEEPALIVE_MS = 30_000;

/** localStorage key for the per-browser subtitle appearance preferences. */
const SUBTITLE_STYLE_KEY = "mariner.player.subtitle-style";

/** A seek lands directly on the media element (instead of restarting the
 *  transcode) while it stays within this much of the transcoded edge. The
 *  edge estimate (media window end) lags the real one by a couple of
 *  segments, and a small forward seek tolerates a brief wait for the next
 *  segment; anything beyond restarts the session at the target. */
const SEEK_EDGE_SLACK_S = 30;

/** A manual quality switch waits up to this long for the target tier's
 *  segment at the current position before switching anyway (best effort —
 *  the current quality keeps playing meanwhile). */
const QUALITY_SWITCH_WAIT_MS = 6_000;

/** Poll interval while waiting for the target tier's playlist to cover the
 *  current position. */
const QUALITY_SWITCH_POLL_MS = 500;

/** The target tier must have a segment at least this far past the current
 *  position (a full segment + slack) so the fragment loaded right after the
 *  switch boundary is already on disk. */
const QUALITY_SWITCH_LOOKAHEAD_S = 8;

/* ------------------------------------------------------------------ */
/*  Client identity (per tab/device)                                   */
/* ------------------------------------------------------------------ */

/**
 * A stable per-tab identity, persisted in sessionStorage so a refresh in the
 * same tab keeps it. The server uses it to tell "the same tab re-opening"
 * (replace its HLS session — quick back/forward) from "a new tab or device"
 * (keep both sessions, subject to the configured concurrency cap). Phone/TV
 * apps will send their own stable device ids here later.
 */
function clientSessionId(): string {
  const KEY = "mariner.player.client-id";
  try {
    const existing = window.sessionStorage.getItem(KEY);
    if (existing) return existing;
    const id = crypto.randomUUID();
    window.sessionStorage.setItem(KEY, id);
    return id;
  } catch {
    // sessionStorage unavailable (privacy mode) or randomUUID missing — a
    // fresh per-load id still isolates this tab. (Not stable across reloads,
    // unlike the sessionStorage path — documented, never a security boundary:
    // the server only uses it to tag the same user's sessions.)
    return Math.random().toString(36).slice(2);
  }
}

/* ------------------------------------------------------------------ */
/*  Internal data-fetching hooks                                       */
/* ------------------------------------------------------------------ */

function useHlsSession(itemId: string, startSeconds: number | null, mode: "direct" | "hls" | null) {
  return useQuery({
    queryKey: playerKeys.hls(itemId, startSeconds),
    queryFn: async () =>
      assertOk(
        await client.streaming.items.hls.get(itemId, {
          start_seconds: startSeconds ?? 0,
          client_session_id: clientSessionId(),
        }),
      ),
    // Sessions expire server-side — reopening the player must re-mint one.
    // Direct play mints nothing: only run the query in HLS mode once the
    // playback mode has been decided.
    enabled: itemId.length > 0 && startSeconds !== null && mode === "hls",
    staleTime: 0,
    // A session is a LIVE server resource: refocusing the tab must NOT
    // re-mint it. The default refetchOnWindowFocus would fetch a new session
    // on every return to the tab, re-attaching the video at the session start
    // and seeking playback back to the resume/seek target.
    refetchOnWindowFocus: false,
    // A 503 means the transcode slot is momentarily held by another session
    // (e.g. another tab under the concurrency cap) — the server frees it
    // when that session ends, so wait it out instead of surfacing the
    // failure overlay. Other errors keep the single retry.
    retry: (failureCount, error) =>
      isApiError(error) && error.code === "service_unavailable" ? failureCount < 5 : failureCount < 1,
    retryDelay: (attempt) => 1_000 + attempt * 1_500,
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

/** Bitrate labels for the fixed rendition ladder (MAR-031: 1080p/720p/480p
 *  at 5000/2800/1400 kbps). Only used before hls.js parses the master
 *  playlist — LEVELS_UPDATED replaces the list with the real measured
 *  values. */
const TIER_BITRATES: Record<string, string> = {
  "1080p": "5.0 Mbps",
  "720p": "2.8 Mbps",
  "480p": "1.4 Mbps",
};

/** Quality options straight from the session response's active tiers, so the
 *  quality tab has a real list before the manifest finishes parsing. Ids are
 *  the ladder indices — the same ids hls.js reports, since the master
 *  playlist variant order matches the ladder order. */
function qualityOptionsFromTiers(tiers: string[]): QualityOption[] {
  const options: QualityOption[] = [
    {
      id: AUTO_QUALITY_ID,
      label: strings.player.auto,
      description: strings.player.recommended,
      bitrate: "",
    },
  ];
  tiers.forEach((tier, i) => {
    options.push({
      id: String(i),
      label: tier,
      bitrate: TIER_BITRATES[tier] ?? "",
    });
  });
  return options;
}

/** Whether a saved position is worth offering to resume from. The server
 *  already applies the 5% floor and marks ≥95% positions completed, so any
 *  in-progress position is meaningful. */
function isResumable(state: PlaybackStateResponse | null): boolean {
  return Boolean(state && !state.completed && state.position_seconds > 0);
}

/** Validate a parsed localStorage value against the SubtitleStyle shape — a
 *  stale app version, a manual edit, or another app's key collision must
 *  never inject an invalid value. Unknown fields fall back per-field instead
 *  of casting (ADR-057: no type assertions as a substitute for runtime
 *  validation). */
function sanitizeSubtitleStyle(value: unknown): SubtitleStyle {
  if (typeof value !== "object" || value === null) return DEFAULT_SUBTITLE_STYLE;
  const v = value as Record<string, unknown>;
  return {
    size: v.size === "sm" || v.size === "lg" ? v.size : "md",
    color: v.color === "yellow" ? "yellow" : "white",
    background: v.background === "solid" || v.background === "none" ? v.background : "translucent",
    position: v.position === "high" ? "high" : "low",
  };
}

/* ------------------------------------------------------------------ */
/*  Direct-play decision                                               */
/* ------------------------------------------------------------------ */

/** Container → MIME base for the browser's `canPlayType` probe. ffprobe
 *  reports `format.format_name` (comma-joined aliases), so each part is
 *  checked. */
const CONTAINER_MIME: Record<string, string> = {
  mp4: "video/mp4",
  m4v: "video/mp4",
  mov: "video/mp4",
  webm: "video/webm",
  mkv: "video/x-matroska",
  matroska: "video/x-matroska",
  ts: "video/mp2t",
  mpegts: "video/mp2t",
  avi: "video/x-msvideo",
  mpg: "video/mpeg",
  mpeg: "video/mpeg",
};

/** Bare container MIME for the probed source, or null when the container
 *  isn't one the browser <video> element understands. Codecs are appended by
 *  the caller — never bake them in here or the probe string would carry two
 *  `codecs=` parameters, which strict media-type parsing rejects. */
function directPlayMime(summary: TechnicalSummary | null): string | null {
  if (!summary?.container) return null;
  return summary.container
    .split(",")
    .map((part) => CONTAINER_MIME[part.trim()])
    .find(Boolean) ?? null;
}

/** RFC 6381 codec hints for `canPlayType` probes. Engines reject simple
 *  names like `"h264"` in the codecs parameter even when they can play the
 *  stream, so map the probed codec names to canonical tags before probing. */
const CODEC_HINTS: Record<string, string> = {
  h264: "avc1.64001F",
  hevc: "hvc1.1.6.L93.B0",
  vp9: "vp09.00.10.08",
  av1: "av01.0.04M.08",
  aac: "mp4a.40.2",
  mp3: "mp4a.40.34",
  opus: "opus",
  vorbis: "vorbis",
  flac: "flac",
};

/** Whether the browser can play the source file directly (no transcode). The
 *  decision is made under the hood — users never choose direct vs HLS. */
function canDirectPlay(video: HTMLVideoElement | null, summary: TechnicalSummary | null): boolean {
  const mime = directPlayMime(summary);
  if (!video || !mime) return false;
  const codecs = [summary?.video_codec, summary?.audio_codec].filter(Boolean) as string[];
  const probes: string[] = [];
  if (codecs.length > 0) {
    // RFC 6381-mapped hints first; the raw names as a last resort for codecs
    // without a mapping that an engine happens to accept by simple name.
    probes.push(`${mime}; codecs="${codecs.map((c) => CODEC_HINTS[c.toLowerCase()] ?? c).join(", ")}"`);
    probes.push(`${mime}; codecs="${codecs.join(", ")}"`);
  } else {
    probes.push(mime);
  }
  try {
    return probes.some((probe) => video.canPlayType(probe) !== "");
  } catch {
    return false;
  }
}

/** Latest-value snapshot shared by the once-bound media handlers and save
 *  intervals, so they never close over a stale itemId/offset. */
interface LiveState {
  itemId: string;
  /** Content-time offset of the current session window (0 = direct play). */
  startSeconds: number;
  /** Total duration in content seconds (probed); 0 while unknown. */
  totalDuration: number;
  /** Media-time length of the transcode window so far (grows); for direct
   *  play this is the full duration once metadata loads. */
  mediaWindowEnd: number;
  nextUp: ItemResponse | null;
}

const BASE_LIVE: LiveState = {
  itemId: "",
  startSeconds: 0,
  totalDuration: 0,
  mediaWindowEnd: 0,
  nextUp: null,
};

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
  /** True once the user has explicitly picked a subtitle (including Off) —
   *  suppresses the default-track auto-select so "Off" stays off. */
  const subtitleChosenRef = useRef(false);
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
  const [idle, setIdle] = useState(true);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<"quality" | "audio" | "subtitles">("quality");
  const [nextUpVisible, setNextUpVisible] = useState(false);
  const [resumeOpen, setResumeOpen] = useState(false);
  /** The position the resume dialog offers — from a continue-watching launch
   *  hint or the playback-state fetch; `null` = nothing to resume. */
  const [resumePosition, setResumePosition] = useState<number | null>(null);
  const [autoplayNext, setAutoplayNext] = useState(true);
  const [subtitle, setSubtitleState] = useState<string | null>(null);
  const [subtitleOffset, setSubtitleOffsetState] = useState(0);
  /* ---- Subtitle appearance — a rendering preference, persisted per browser
     (localStorage), so it survives reloads and applies to every item. ---- */
  const [subtitleStyle, setSubtitleStyleState] = useState<SubtitleStyle>(() => {
    try {
      const raw = window.localStorage.getItem(SUBTITLE_STYLE_KEY);
      if (raw) return sanitizeSubtitleStyle(JSON.parse(raw));
    } catch {
      // Corrupt or unavailable storage — defaults are fine.
    }
    return DEFAULT_SUBTITLE_STYLE;
  });
  const setSubtitleStyle = useCallback((style: SubtitleStyle) => {
    setSubtitleStyleState(style);
    try {
      window.localStorage.setItem(SUBTITLE_STYLE_KEY, JSON.stringify(style));
    } catch {
      // Storage unavailable (privacy mode) — the change just doesn't persist.
    }
  }, []);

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

  /* ---- Save the current position immediately — used when the player
     closes (mini-player close, leaving the page without pausing) or the tab
     hides, so the resume point is never older than the last 10s tick. Also
     invalidates continue-watching so the home screen picks up the new
     position without a manual refresh. ---- */
  const persistNow = useCallback(() => {
    const { itemId, totalDuration, startSeconds } = liveRef.current;
    const pos = (videoRef.current?.currentTime ?? positionRef.current) + startSeconds;
    if (itemId.length > 0 && pos > 0 && totalDuration > 0) {
      void client.playback.items.playback_state
        .put(
          itemId,
          { position_seconds: pos, duration_seconds: totalDuration },
          { keepalive: true },
        )
        .catch(() => {
          // Position lost for this session — acceptable for v1.
        });
    }
    void queryClient.invalidateQueries({ queryKey: itemKeys.continueWatching });
  }, [queryClient]);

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

  useEffect(() => {
    if (!hlsSession) return;
    const onPageHide = () => {
      persistNow();
      endSession();
    };
    window.addEventListener("pagehide", onPageHide);
    return () => window.removeEventListener("pagehide", onPageHide);
  }, [hlsSession, endSession, persistNow]);

  /* ---- Reset per item (navigating /player/A → /player/B keeps the same
     provider instance — stale media state must not leak across items). ---- */
  useEffect(() => {
    autoPlayRef.current = false;
    subtitleChosenRef.current = false;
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
    setSubtitleState(null);
    setSubtitleOffsetState(0);
  }, [activeItemId]);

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
  useEffect(() => {
    const video = videoRef.current;
    if (!video || !activeItemId || mode === null || startSeconds === null) return;

    if (mode === "direct") {
      // The native element handles seeking; resume positions apply once the
      // metadata arrives (pendingSeek consumed in onCanPlay).
      setPreparingStream(false);
      video.src = `/api/v1/items/${activeItemId}/stream`;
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
      setPreparingStream(false);

      let Hls: typeof HlsType;
      try {
        Hls = (hlsClass ??= await hlsModulePromise);
      } catch {
        // The hls.js chunk failed to load — surface the failure overlay
        // instead of hanging on a black frame.
        if (!isDisposed()) {
          setVideoError(strings.player.streamError);
          setBuffering(false);
        }
        return;
      }

      if (Hls.isSupported()) {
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
            hlsInstance.currentLevel = Number(chosen);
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
          setVideoError(strings.player.streamError);
          setBuffering(false);
        });

        hlsInstance.loadSource(hlsUrl);
        hlsInstance.attachMedia(video);
      } else if (video.canPlayType("application/vnd.apple.mpegurl") !== "") {
        // Safari's native HLS — no hls.js needed.
        video.src = hlsUrl;
      } else {
        setVideoError(strings.player.streamError);
        setBuffering(false);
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

    setPreparingStream(true);
    const sessionId = hlsSession?.session_id;
    if (!sessionId) {
      return () => {
        disposed = true;
        abort.abort();
      };
    }
    void waitForManifestReady(sessionId, "master.m3u8", { signal: abort.signal }).then((ready) => {
      if (isDisposed()) return;
      if (!ready) {
        setPreparingStream(false);
        setVideoError(strings.player.streamTimeout);
        setBuffering(false);
        return;
      }
      void startPlayback();
    });

    return () => {
      disposed = true;
      abort.abort();
      if (hls && hlsClass) {
        hls.off(hlsClass.Events.LEVELS_UPDATED);
        hls.off(hlsClass.Events.LEVEL_SWITCHED);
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
  }, [activeItemId, mode, startSeconds, hlsUrl, hlsSession?.session_id]);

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

  /* ---- <video> event wiring. The element only exists while an item is
     active (it mounts with the stage), so the effect re-runs per item; the
     handlers read values it needs from refs so they stay fresh. The deps are
     deliberately narrow: `mutate` is identity-stable, and the volume/mute the
     element starts with are read from refs (synced each render) so changing
     the volume slider never re-wires the listeners. ---- */
  const { mutate: persistPosition } = savePosition;
  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;

    video.volume = volumeRef.current / 100;
    video.muted = mutedRef.current;

    const onPlay = () => setPlaying(true);
    const onPause = () => setPlaying(false);
    const onTimeUpdate = () => {
      positionRef.current = video.currentTime;
      setPosition(video.currentTime + liveRef.current.startSeconds);
    };
    const onDurationChange = () => {
      const d = video.duration;
      if (Number.isFinite(d) && d > 0) {
        liveRef.current.mediaWindowEnd = d;
        // No probed total (direct play, or an unprobed item) → the real
        // duration comes from the element itself.
        if (totalDurationRef.current <= 0) {
          totalDurationRef.current = d;
          setDuration(liveRef.current.startSeconds + d);
        }
      }
    };
    const onProgress = () => {
      if (video.buffered.length > 0) {
        setBuffered(video.buffered.end(video.buffered.length - 1) + liveRef.current.startSeconds);
      }
    };
    const onWaiting = () => setBuffering(true);
    const onSeeked = () => setBuffering(false);
    const onCanPlay = () => {
      setBuffering(false);
      // Direct play: apply the resume position once metadata is here (HLS
      // sessions already start at the right place) and start playback.
      if (modeRef.current === "direct") {
        if (pendingSeekRef.current != null) {
          video.currentTime = pendingSeekRef.current;
          pendingSeekRef.current = null;
        }
        if (autoPlayRef.current) {
          void attemptPlay(video)?.catch(() => {
            // Autoplay blocked (or not ready yet) — the play button stays visible.
          });
        }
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
      const total = totalDurationRef.current;
      if (total > 0) {
        persistPosition({
          positionSeconds: video.currentTime + liveRef.current.startSeconds || total,
          durationSeconds: total,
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
  }, [activeItemId, persistPosition]);

  /* ---- Auto-select the default subtitle track once tracks arrive, unless
     the user has already chosen (including choosing Off). ---- */
  useEffect(() => {
    if (subtitleChosenRef.current || subtitle !== null) return;
    const defaultTrack = subtitleTracks?.find((track) => track.is_default);
    if (defaultTrack) setSubtitleState(defaultTrack.id);
  }, [subtitleTracks, subtitle]);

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

  /* ---- Persist position every 10s while playing. ---- */
  useEffect(() => {
    if (!playing || totalDurationRef.current <= 0) return;
    const interval = setInterval(() => {
      savePosition.mutate({
        positionSeconds: positionRef.current + liveRef.current.startSeconds,
        durationSeconds: totalDurationRef.current,
      });
    }, POSITION_SAVE_INTERVAL_MS);
    return () => clearInterval(interval);
  }, [playing, savePosition]);

  /* ---- Persist on pause / ended (playing → paused transition only). ---- */
  useEffect(() => {
    if (wasPlayingRef.current && !playing && positionRef.current + liveRef.current.startSeconds > 0 && totalDurationRef.current > 0) {
      savePosition.mutate({
        positionSeconds: positionRef.current + liveRef.current.startSeconds,
        durationSeconds: totalDurationRef.current,
      });
    }
    wasPlayingRef.current = playing;
  }, [playing, savePosition]);

  /* ---- Persist on real unmount (refresh/close — fire-and-forget, cleanup
     can't await). Values are read from refs so the latest position and the
     correct content-time offset are used. ---- */
  useEffect(() => {
    const video = videoRef.current;
    return () => {
      const { itemId: id, duration: dur, startSeconds: start } = unmountRef.current;
      const pos = (video?.currentTime ?? positionRef.current) + start;
      if (pos > 0 && dur > 0) {
        // keepalive: the browser cancels plain fetches during pagehide/close;
        // without it the final position delta is dropped on refresh.
        void client.playback.items.playback_state
          .put(id, { position_seconds: pos, duration_seconds: dur }, { keepalive: true })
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
  }, [persistNow]);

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
  }, [location.pathname, navigate]);

  const exitMini = useCallback(() => setIsMini(false), []);

  const setSubtitle = useCallback((id: string | null) => {
    subtitleChosenRef.current = true;
    setSubtitleState(id);
  }, []);

  const setSubtitleOffset = useCallback((seconds: number) => {
    setSubtitleOffsetState(Math.max(-30, Math.min(30, seconds)));
  }, []);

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
      // Direct play seeks natively — its "window" is the whole file, so the
      // buffered region always starts at 0; HLS windows start at the resume/
      // far-seek target.
      sessionStart: mode === "direct" ? 0 : (startSeconds ?? 0),
      videoRef,
      stageRef,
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
      hlsError, shouldOfferResume, resumePosition, qualityLevels, activeQuality, startSeconds,
      playing, position, duration, buffered, volume, muted, isFullscreen,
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
  );
}
