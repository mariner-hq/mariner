import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { mockNextUp, mockPlayer, type PlayerContext } from "@/lib/mock";
import { playerKeys } from "@/lib/query-keys";

/** Seconds before the next-up card auto-plays. */
export const NEXT_UP_COUNTDOWN = 10;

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
  const [castDeviceId, setCastDeviceId] = useState("dev-browser");

  /* Simulated playback clock. */
  useEffect(() => {
    if (!playing || buffering) return;
    const interval = setInterval(() => {
      setPosition((value) => Math.min(ctx.duration, value + 1));
    }, 1_000);
    return () => clearInterval(interval);
  }, [playing, buffering, ctx.duration]);

  useEffect(() => {
    if (playing && position >= ctx.duration) {
      setPlaying(false);
      setNextUpVisible(true);
    }
  }, [playing, position, ctx.duration]);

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

  function startPlayback(fromSeconds: number) {
    setShowRecap(false);
    setShowSkipIntro(true);
    setResumeOpen(false);
    setNextUpVisible(false);
    setPosition(fromSeconds);
    setBuffering(true);
    window.setTimeout(() => {
      setBuffering(false);
      setPlaying(true);
    }, 1_200);
  }

  function togglePlay() {
    if (playing) {
      setPlaying(false);
      return;
    }
    if (nextUpVisible) {
      startPlayback(0);
      return;
    }
    startPlayback(position >= ctx.duration ? 0 : position);
  }

  function onSeek(seconds: number) {
    setPosition(seconds);
    setShowSkipIntro(seconds < ctx.introEndSeconds);
  }

  function toggleFullscreen() {
    const element = containerRef.current;
    if (!element) return;
    if (document.fullscreenElement) {
      void document.exitFullscreen();
    } else {
      void element.requestFullscreen();
    }
  }

  const castDevice = ctx.devices.find((device) => device.id === castDeviceId);
  const showChrome = !idle || !playing;
  const activeChapter = [...ctx.chapters].reverse().find((chapter) => chapter.time <= position) ?? ctx.chapters[0];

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
    derived: { castDevice, showChrome, activeChapter },
    actions: {
      poke,
      togglePlay,
      onSeek,
      startPlayback,
      toggleFullscreen,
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
      onReplay: () => onSeek(Math.max(0, position - 10)),
      onForward: () => onSeek(Math.min(ctx.duration, position + 10)),
    },
  };
}
