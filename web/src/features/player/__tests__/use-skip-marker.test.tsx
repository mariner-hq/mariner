import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ReactNode } from "react";
import type { components } from "@/types/api";
import {
  PlayerContext,
  PlayerPositionContext,
  type PlayerContextValue,
  type PlayerPositionContextValue,
} from "@/features/player/hooks/use-player";
import {
  resolveSkipMarker,
  SKIP_COUNTDOWN,
  useSkipMarker,
} from "@/features/player/hooks/use-skip-marker";

type MarkersResponse = components["schemas"]["MarkersResponse"];

function markersOf(...entries: Array<Record<string, unknown>>): MarkersResponse {
  // Terminal analysis state — the pill tests don't exercise the polling.
  return { markers: entries as MarkersResponse["markers"], analysis_status: "completed" };
}

const INTRO = {
  id: "m-intro",
  kind: "intro",
  start_seconds: 60,
  end_seconds: 90,
  source: "detection",
  confidence: 0.8,
};
const CREDITS = {
  id: "m-credits",
  kind: "credits",
  start_seconds: 2000,
  end_seconds: 2150,
  source: "detection",
  confidence: 0.8,
};

describe("resolveSkipMarker", () => {
  it("is null without markers or before any window", () => {
    expect(resolveSkipMarker(null, 10, 3000)).toBeNull();
    expect(resolveSkipMarker(markersOf(INTRO), 10, 3000)).toBeNull();
  });

  it("shows the intro inside its window and targets its end", () => {
    // Entry margin: 5s before the intro starts.
    expect(resolveSkipMarker(markersOf(INTRO), 55, 3000)).toEqual({
      kind: "intro",
      target: 90,
      showcase: false,
    });
    expect(resolveSkipMarker(markersOf(INTRO), 60, 3000)).toEqual({
      kind: "intro",
      target: 90,
      showcase: false,
    });
    // The window ends AT the intro's end — a pill past it would seek
    // BACKWARD (the target is the intro end). At the end itself it shows.
    expect(resolveSkipMarker(markersOf(INTRO), 90, 3000)).toEqual({
      kind: "intro",
      target: 90,
      showcase: false,
    });
    expect(resolveSkipMarker(markersOf(INTRO), 91, 3000)).toBeNull();
    expect(resolveSkipMarker(markersOf(INTRO), 95, 3000)).toBeNull();
  });

  it("skips markers with no end (no target, D-4) and prefers precedence-ordered entries", () => {
    const noEnd = { ...INTRO, end_seconds: null };
    expect(resolveSkipMarker(markersOf(noEnd), 60, 3000)).toBeNull();
    // A manual entry before a detected one wins (server orders them; the
    // client trusts the first).
    const manual = { ...INTRO, start_seconds: 50, end_seconds: 85, source: "manual" };
    expect(resolveSkipMarker(markersOf(manual, INTRO), 55, 3000)).toEqual({
      kind: "intro",
      target: 85,
      showcase: false,
    });
  });

  it("credits: eligible [start−30, min(end+5, duration−0.5)] — showcase before the window", () => {
    // T-30 showcase: the pill is eligible from 30s before the credits start,
    // flagged so it can show without a countdown.
    const toEnd = { ...CREDITS, end_seconds: 2999 };
    expect(resolveSkipMarker(markersOf(toEnd), 1970, 3000)).toEqual({
      kind: "credits",
      target: 2999.5,
      showcase: true,
    });
    expect(resolveSkipMarker(markersOf(toEnd), 1994, 3000)).toEqual({
      kind: "credits",
      target: 2999.5,
      showcase: true,
    });
    expect(resolveSkipMarker(markersOf(toEnd), 1969, 3000)).toBeNull();
    // In the actual window (within 5s of the start) the showcase flag drops.
    expect(resolveSkipMarker(markersOf(toEnd), 1995, 3000)).toEqual({
      kind: "credits",
      target: 2999.5,
      showcase: false,
    });
    // Runs to the file end (end within 2s of duration) → clamp so `ended`
    // fires and the next-up flow proceeds.
    expect(resolveSkipMarker(markersOf(toEnd), 2000, 3000)).toEqual({
      kind: "credits",
      target: 2999.5,
      showcase: false,
    });
    // Post-credit scenes: land after the credits, before the scene; the pill
    // disappears the moment the playhead passes the credits (D-5) — a click
    // after the end would rewind into the credits.
    const withScene = { ...CREDITS, end_seconds: 2800 };
    expect(resolveSkipMarker(markersOf(withScene), 2000, 3000)).toEqual({
      kind: "credits",
      target: 2800,
      showcase: false,
    });
    expect(resolveSkipMarker(markersOf(withScene), 2800, 3000)).toEqual({
      kind: "credits",
      target: 2800,
      showcase: false,
    });
    expect(resolveSkipMarker(markersOf(withScene), 2801, 3000)).toBeNull();
    expect(resolveSkipMarker(markersOf(withScene), 2806, 3000)).toBeNull();
  });

  it("credits win over a stale intro window near the end", () => {
    expect(resolveSkipMarker(markersOf(INTRO, CREDITS), 2010, 3000)).toEqual({
      kind: "credits",
      target: 2150,
      showcase: false,
    });
  });
});

/* ------------------------------------------------------------------ */
/*  Hook state machine — wrapped in the two player contexts            */
/* ------------------------------------------------------------------ */

function makePlayerValue(overrides: Partial<PlayerContextValue> = {}): PlayerContextValue {
  return {
    item: null,
    season: null,
    subtitleTracks: [],
    trickplay: null,
    markers: null,
    nextUp: null,
    nextUpSeason: null,
    nextUpDurationMinutes: undefined,
    playbackState: null,
    hlsError: false,
    shouldOfferResume: false,
    resumePosition: null,
    qualityLevels: [],
    activeQuality: "auto",
    qualityControllable: false,
    videoRef: { current: null },
    stageRef: { current: null },
    state: {
      playing: true,
      volume: 100,
      muted: false,
      isFullscreen: false,
      buffering: false,
      preparingStream: false,
      offline: false,
      idle: false,
      videoError: null,
      settingsOpen: false,
      settingsTab: "quality",
      nextUpVisible: false,
      resumeOpen: false,
      autoplayNext: true,
      subtitle: null,
      subtitleOffset: 0,
      subtitleStyle: { size: "md", color: "white", background: "translucent", position: "low" },
      loading: false,
      isHlsReady: true,
      isMini: false,
      mode: "direct",
    },
    derived: { showChrome: true },
    actions: {
      poke: vi.fn(),
      togglePlay: vi.fn(),
      seek: vi.fn(),
      seekBy: vi.fn(),
      replay: vi.fn(),
      forward: vi.fn(),
      setVolume: vi.fn(),
      changeVolume: vi.fn(),
      toggleMute: vi.fn(),
      toggleFullscreen: vi.fn(),
      togglePip: vi.fn(),
      openSettings: vi.fn(),
      openSubtitles: vi.fn(),
      closeSettings: vi.fn(),
      setSubtitle: vi.fn(),
      setSubtitleOffset: vi.fn(),
      setSubtitleStyle: vi.fn(),
      setQuality: vi.fn(),
      setSettingsOpen: vi.fn(),
      setSettingsTab: vi.fn(),
      setNextUpVisible: vi.fn(),
      setAutoplayNext: vi.fn(),
      setResumeOpen: vi.fn(),
      resumeFromPosition: vi.fn(),
      refetchHls: vi.fn(),
      dismissError: vi.fn(),
      open: vi.fn(),
      leave: vi.fn(),
      closeMini: vi.fn(),
      enterMini: vi.fn(),
      exitMini: vi.fn(),
    },
    ...overrides,
  };
}

function makePositionValue(position: number, duration = 3000): PlayerPositionContextValue {
  return { position, duration, buffered: position, sessionStart: 0, seekingDisabled: false };
}

function Wrapper({ children, markers, position, seek }: {
  children: ReactNode;
  markers: MarkersResponse | null;
  position: number;
  seek: ReturnType<typeof vi.fn>;
}) {
  const player = makePlayerValue({ markers, actions: { ...makePlayerValue().actions, seek } });
  return (
    <PlayerContext.Provider value={player}>
      <PlayerPositionContext.Provider value={makePositionValue(position)}>
        {children}
      </PlayerPositionContext.Provider>
    </PlayerContext.Provider>
  );
}

describe("useSkipMarker", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("shows while inside the intro window and auto-dismisses at the countdown end (never auto-skips)", () => {
    vi.useFakeTimers();
    const seek = vi.fn();
    const { result } = renderHook(() => useSkipMarker(), {
      wrapper: ({ children }) => (
        <Wrapper markers={markersOf(INTRO)} position={60} seek={seek}>{children}</Wrapper>
      ),
    });

    expect(result.current.visible).toBe(true);
    expect(result.current.kind).toBe("intro");
    expect(result.current.countdown).toBe(SKIP_COUNTDOWN);

    // Countdown runs down but does not seek.
    act(() => {
      vi.advanceTimersByTime(SKIP_COUNTDOWN * 1000);
    });
    expect(seek).not.toHaveBeenCalled();
    expect(result.current.visible).toBe(false);
  });

  it("clicking skips to the marker end and suppresses until the window is exited", () => {
    const seek = vi.fn();
    const { result } = renderHook(() => useSkipMarker(), {
      wrapper: ({ children }) => (
        <Wrapper markers={markersOf(INTRO)} position={60} seek={seek}>{children}</Wrapper>
      ),
    });
    expect(result.current.visible).toBe(true);

    act(() => result.current.onSkip());
    expect(seek).toHaveBeenCalledWith(90);
    expect(result.current.visible).toBe(false);
  });

  it("re-entry after leaving the window re-shows the pill (no permanent suppression)", () => {
    vi.useFakeTimers();
    const seek = vi.fn();
    let position = 60;
    const { rerender, result } = renderHook(() => useSkipMarker(), {
      wrapper: ({ children }) => (
        <Wrapper markers={markersOf(INTRO)} position={position} seek={seek}>{children}</Wrapper>
      ),
    });
    expect(result.current.visible).toBe(true);

    // Auto-dismiss.
    act(() => {
      vi.advanceTimersByTime(SKIP_COUNTDOWN * 1000);
    });
    expect(result.current.visible).toBe(false);

    // Still inside the window → stays hidden.
    rerender();
    expect(result.current.visible).toBe(false);

    // Leave the window, then scrub back in → shows again.
    position = 200;
    rerender();
    expect(result.current.visible).toBe(false);
    position = 55;
    rerender();
    expect(result.current.visible).toBe(true);
  });

  it("credits seek clamps to just before the end so next-up fires", () => {
    const toEnd = { ...CREDITS, end_seconds: 2999 };
    const seek = vi.fn();
    const { result } = renderHook(() => useSkipMarker(), {
      wrapper: ({ children }) => (
        <Wrapper markers={markersOf(toEnd)} position={2000} seek={seek}>{children}</Wrapper>
      ),
    });
    act(() => result.current.onSkip());
    expect(seek).toHaveBeenCalledWith(2999.5);
  });

  it("credits T-30 showcase persists without the countdown; the countdown takes over in the window", () => {
    vi.useFakeTimers();
    const seek = vi.fn();
    let position = 1970; // start − 30 → showcase zone
    const { rerender, result } = renderHook(() => useSkipMarker(), {
      wrapper: ({ children }) => (
        <Wrapper markers={markersOf(CREDITS)} position={position} seek={seek}>{children}</Wrapper>
      ),
    });

    expect(result.current.visible).toBe(true);
    expect(result.current.showcase).toBe(true);

    // In the showcase the pill does NOT auto-dismiss — it stays as a
    // heads-up that the episode is ending.
    act(() => {
      vi.advanceTimersByTime(SKIP_COUNTDOWN * 1000 * 3);
    });
    expect(result.current.visible).toBe(true);

    // Skipping from the showcase seeks to the credits' end and suppresses.
    act(() => result.current.onSkip());
    expect(seek).toHaveBeenCalledWith(2150);
    expect(result.current.visible).toBe(false);

    // Leave the eligibility window entirely (as the skip seek does), then
    // re-enter the actual window → countdown behavior returns.
    position = 2200;
    rerender();
    expect(result.current.visible).toBe(false);
    position = 2000;
    rerender();
    expect(result.current.visible).toBe(true);
    expect(result.current.showcase).toBe(false);
    act(() => {
      vi.advanceTimersByTime(SKIP_COUNTDOWN * 1000);
    });
    expect(result.current.visible).toBe(false);
  });
});
