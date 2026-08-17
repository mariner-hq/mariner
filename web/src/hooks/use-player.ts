import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { mockNextUp, mockPlayer, type PlayerContext } from "@/lib/mock";
import { playerKeys } from "@/lib/query-keys";
import { BROWSER_DEVICE_ID } from "@/lib/constants";

/** Seconds before the next-up card auto-plays. */
export const NEXT_UP_COUNTDOWN = 10;

/** The settings drawer's tabs — the subtitles affordance opens on its own tab. */
export type SettingsTab = "quality" | "audio" | "subtitles";

export type { PlayerCastDevice, PlayerChapter, PlayerAudioTrack, PlayerQuality, PlayerSubtitleTrack } from "@/lib/mock";

/** Player context (mock episode). The page never imports fixtures directly —
 *  it consumes this hook; the API swap replaces the queryFn body. */
export function usePlayerContext() {
  return useQuery({
    queryKey: playerKeys.context,
    queryFn: async () => mockPlayer,
    initialData: mockPlayer,
  });
}

/**
 * The player's playback state machine (ADR-033 §1: pages own state via hooks,
 * components stay presentational). Exposes the mock context, every state the
 * chrome components need, and the actions they trigger. Media is simulated —
 * no stream integration yet.
 *
 * `actions` and `derived` are referentially stable so memoized chrome leaves
 * (the dialogs, panels, top bar) only re-render when the values they actually
 * consume change — the 1 Hz position tick never re-renders a closed dialog.
 */
export function usePlayer() {
  const { data } = usePlayerContext();
  const ctx: PlayerContext = data ?? mockPlayer;
  const containerRef = useRef<HTMLDivElement>(null);

  const [playing, setPlaying] = useState(false);
  const [position, setPosition] = useState(0);
  const buffered = ctx.duration * 0.75;
  const [volume, setVolume] = useState(70);
  const [muted, setMuted] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);

  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("quality");
  const [chaptersOpen, setChaptersOpen] = useState(false);
  const [castOpen, setCastOpen] = useState(false);
  const [resumeOpen, setResumeOpen] = useState(true);
  const [showRecap, setShowRecap] = useState(ctx.hasRecap);
  const [showSkipIntro, setShowSkipIntro] = useState(false);
  const [nextUpVisible, setNextUpVisible] = useState(false);
  const [autoplayNext, setAutoplayNext] = useState(true);

  const [buffering, setBuffering] = useState(false);
  const [offline, setOffline] = useState(false);
  const [idle, setIdle] = useState(true);

  const [quality, setQuality] = useState("q-auto");
  const [audio, setAudio] = useState("au-1");
  const [subtitle, setSubtitle] = useState<string | null>(null);
  const [castDeviceId, setCastDeviceId] = useState(BROWSER_DEVICE_ID);

  /* Simulated playback clock. The end-of-playback transition runs in the
     interval callback (not a separate effect watching derived state —
     ADR-042), keyed off a ref that the tick updates synchronously. Never
     call setState inside a state updater (React updaters must be pure). */
  const positionRef = useRef(0);
  useEffect(() => {
    positionRef.current = position;
  }, [position]);

  useEffect(() => {
    if (!playing || buffering) return;
    const interval = setInterval(() => {
      const next = Math.min(ctx.duration, positionRef.current + 1);
      positionRef.current = next;
      setPosition(next);
      if (next >= ctx.duration) {
        setPlaying(false);
        setNextUpVisible(true);
      }
    }, 1_000);
    return () => clearInterval(interval);
  }, [playing, buffering, ctx.duration]);

  /* Buffering → playing transition, effect-owned so the timeout can't fire
     after an early unmount or a second startPlayback. */
  useEffect(() => {
    if (!buffering) return;
    const timeout = window.setTimeout(() => {
      setBuffering(false);
      setPlaying(true);
    }, 1_200);
    return () => window.clearTimeout(timeout);
  }, [buffering]);

  /* Auto-hide chrome after 2.5s idle (07 main controls). */
  const poke = useCallback(() => setIdle(false), []);
  useEffect(() => {
    if (idle) return;
    const timeout = setTimeout(() => setIdle(true), 2_500);
    return () => clearTimeout(timeout);
  }, [idle]);

  /* Real offline detection. */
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

  useEffect(() => {
    const onChange = () => setIsFullscreen(Boolean(document.fullscreenElement));
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, []);

  const startPlayback = useCallback(
    (fromSeconds: number) => {
      setShowRecap(false);
      // The skip-intro pill only makes sense before the intro ends — resuming
      // mid-episode must not offer to seek back to 0:45.
      setShowSkipIntro(fromSeconds < ctx.introEndSeconds);
      setResumeOpen(false);
      setNextUpVisible(false);
      setPosition(fromSeconds);
      setBuffering(true);
    },
    [ctx.introEndSeconds],
  );

  const togglePlay = useCallback(() => {
    if (playing) {
      setPlaying(false);
      return;
    }
    if (nextUpVisible) {
      startPlayback(0);
      return;
    }
    startPlayback(position >= ctx.duration ? 0 : position);
  }, [playing, nextUpVisible, position, ctx.duration, startPlayback]);

  const onSeek = useCallback(
    (seconds: number) => {
      setPosition(seconds);
      setShowSkipIntro(seconds < ctx.introEndSeconds);
    },
    [ctx.introEndSeconds],
  );

  const onReplay = useCallback(() => onSeek(Math.max(0, position - 10)), [onSeek, position]);
  const onForward = useCallback(
    () => onSeek(Math.min(ctx.duration, position + 10)),
    [onSeek, ctx.duration, position],
  );

  const toggleFullscreen = useCallback(() => {
    const element = containerRef.current;
    if (!element) return;
    if (document.fullscreenElement) {
      void document.exitFullscreen();
    } else {
      void element.requestFullscreen();
    }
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
  const openChapters = useCallback(() => setChaptersOpen(true), []);
  const closeChapters = useCallback(() => setChaptersOpen(false), []);
  const openCast = useCallback(() => setCastOpen(true), []);
  const closeCast = useCallback(() => setCastOpen(false), []);

  const derived = useMemo(
    () => ({
      castDevice: ctx.devices.find((device) => device.id === castDeviceId),
      showChrome: !idle || !playing,
      activeChapter: [...ctx.chapters].reverse().find((chapter) => chapter.time <= position) ?? ctx.chapters[0],
    }),
    [ctx.devices, ctx.chapters, castDeviceId, idle, playing, position],
  );

  return {
    ctx,
    containerRef,
    nextUpData: mockNextUp,
    state: {
      playing,
      position,
      buffered,
      volume,
      muted,
      isFullscreen,
      settingsOpen,
      settingsTab,
      chaptersOpen,
      castOpen,
      resumeOpen,
      showRecap,
      showSkipIntro,
      nextUpVisible,
      autoplayNext,
      buffering,
      offline,
      idle,
      quality,
      audio,
      subtitle,
      castDeviceId,
    },
    derived,
    actions: {
      poke,
      togglePlay,
      onSeek,
      startPlayback,
      toggleFullscreen,
      openSettings,
      openSubtitles,
      closeSettings,
      openChapters,
      closeChapters,
      openCast,
      closeCast,
      setResumeOpen,
      setShowRecap,
      setAutoplayNext,
      setNextUpVisible,
      setSettingsOpen,
      setChaptersOpen,
      setCastOpen,
      setCastDeviceId,
      setVolume,
      setMuted,
      setQuality,
      setAudio,
      setSubtitle,
      onReplay,
      onForward,
    },
  };
}
