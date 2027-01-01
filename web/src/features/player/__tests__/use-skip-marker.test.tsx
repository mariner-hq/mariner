import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi, type Mock } from "vitest";
import type { ReactNode } from "react";
import type { components } from "@/types/api";
import {
  PlayerContext,
  PlayerPositionContext,
  type PlayerContextValue,
  type PlayerPositionContextValue,
} from "@/features/player/hooks/use-player";
import { resolveSkipMarker, useSkipMarker } from "@/features/player/hooks/use-skip-marker";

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
    expect(resolveSkipMarker(markersOf(INTRO), 55, 3000)).toEqual({ kind: "intro", target: 90 });
    expect(resolveSkipMarker(markersOf(INTRO), 60, 3000)).toEqual({ kind: "intro", target: 90 });
    // The window ends AT the intro's end: a pill past it would seek backward.
    expect(resolveSkipMarker(markersOf(INTRO), 90, 3000)).toEqual({ kind: "intro", target: 90 });
    expect(resolveSkipMarker(markersOf(INTRO), 91, 3000)).toBeNull();
    expect(resolveSkipMarker(markersOf(INTRO), 95, 3000)).toBeNull();
  });

  it("skips markers with no end (no target, D-4) and prefers precedence-ordered entries", () => {
    const noEnd = { ...INTRO, end_seconds: null };
    expect(resolveSkipMarker(markersOf(noEnd), 60, 3000)).toBeNull();
    // A manual entry before a detected one wins: the server orders them.
    const manual = { ...INTRO, start_seconds: 50, end_seconds: 85, source: "manual" };
    expect(resolveSkipMarker(markersOf(manual, INTRO), 55, 3000)).toEqual({
      kind: "intro",
      target: 85,
    });
  });

  it("credits: eligible [start−30, min(end, duration−0.5)] across the whole band", () => {
    // Eligible from 30s before the credits start through their end: one window.
    const toEnd = { ...CREDITS, end_seconds: 2999 };
    expect(resolveSkipMarker(markersOf(toEnd), 1970, 3000)).toEqual({
      kind: "credits",
      target: 2999.5,
    });
    expect(resolveSkipMarker(markersOf(toEnd), 1994, 3000)).toEqual({
      kind: "credits",
      target: 2999.5,
    });
    expect(resolveSkipMarker(markersOf(toEnd), 1969, 3000)).toBeNull();
    expect(resolveSkipMarker(markersOf(toEnd), 2000, 3000)).toEqual({
      kind: "credits",
      target: 2999.5,
    });
    // Runs to the file end (end within 2s) → clamp so `ended` fires for next-up.
    expect(resolveSkipMarker(markersOf(toEnd), 2999, 3000)).toEqual({
      kind: "credits",
      target: 2999.5,
    });
    // Post-credit scenes: the pill disappears once the playhead passes the
    // credits, since a click after the end would rewind into them.
    const withScene = { ...CREDITS, end_seconds: 2800 };
    expect(resolveSkipMarker(markersOf(withScene), 2000, 3000)).toEqual({
      kind: "credits",
      target: 2800,
    });
    expect(resolveSkipMarker(markersOf(withScene), 2800, 3000)).toEqual({
      kind: "credits",
      target: 2800,
    });
    expect(resolveSkipMarker(markersOf(withScene), 2801, 3000)).toBeNull();
    expect(resolveSkipMarker(markersOf(withScene), 2806, 3000)).toBeNull();
  });

  it("credits win over a stale intro window near the end", () => {
    expect(resolveSkipMarker(markersOf(INTRO, CREDITS), 2010, 3000)).toEqual({
      kind: "credits",
      target: 2150,
    });
  });
});

function makePlayerValue(overrides: Partial<PlayerContextValue> = {}): PlayerContextValue {
  return {
    item: null,
    season: null,
    subtitleTracks: [],
    audioTracks: [],
    activeAudio: null,
    trickplay: null,
    markers: null,
    chapters: [],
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
    hdrToggleAvailable: false,
    hdrEnabled: false,
    hdrTransitioning: false,
    hdrKind: "hdr",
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
      episodesOpen: false,
      settingsTab: "quality",
      chatOpen: false,
      nextUpVisible: false,
      resumeOpen: false,
      autoplayNext: true,
      nextUpWait: 10,
      subtitle: null,
      subtitleOffset: 0,
      subtitleStyle: { size: "md", color: "white", background: "translucent", position: "low" },
      loading: false,
      isHlsReady: true,
      isMini: false,
      playback: { mode: "direct", reason: "direct_supported" },
    },
    derived: { showChrome: true },
    party: null,
    actions: {
      poke: vi.fn(),
      togglePlay: vi.fn(),
      seek: vi.fn(),
      seekExact: vi.fn<(seconds: number) => void>(),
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
      openChat: vi.fn(),
      closeChat: vi.fn(),
      setSubtitle: vi.fn(),
      setAudio: vi.fn(),
      clearPartyBurn: vi.fn(),
      setSubtitleOffset: vi.fn(),
      setSubtitleStyle: vi.fn(),
      setQuality: vi.fn(),
    setHdrEnabled: vi.fn(),
      openEpisodes: vi.fn(),
      closeDrawer: vi.fn(),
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
      openParty: vi.fn(),
      leaveParty: vi.fn(async () => {}),
      requestPartyLeave: vi.fn(),
    },
    ...overrides,
  };
}

function makePositionValue(position: number, duration = 3000): PlayerPositionContextValue {
  return { position, duration, buffered: position, sessionStart: 0, seekingDisabled: false };
}

function Wrapper({ children, markers, position, seekExact, state }: {
  children: ReactNode;
  markers: MarkersResponse | null;
  position: number;
  seekExact: Mock<(seconds: number) => void>;
  state?: Partial<PlayerContextValue["state"]>;
}) {
  const player = makePlayerValue({
    markers,
    state: { ...makePlayerValue().state, ...state },
    actions: { ...makePlayerValue().actions, seekExact },
  });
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
    vi.clearAllMocks();
  });

  it("is visible for the whole intro range and hides only when the playhead passes its end", () => {
    const seekExact = vi.fn<(seconds: number) => void>();
    let position = 55;
    const { rerender, result } = renderHook(() => useSkipMarker(), {
      wrapper: ({ children }) => (
        <Wrapper markers={markersOf(INTRO)} position={position} seekExact={seekExact}>{children}</Wrapper>
      ),
    });

    for (position = 55; position <= 90; position += 1) {
      rerender();
      expect(result.current.visible).toBe(true);
      expect(result.current.kind).toBe("intro");
    }

    // Past the end the pill disappears: a stale pill would seek backward.
    position = 91;
    rerender();
    expect(result.current.visible).toBe(false);

    position = 60;
    rerender();
    expect(result.current.visible).toBe(true);
  });

  it("a click seeks exactly to the marker end and hides the pill for the current window", () => {
    const seekExact = vi.fn<(seconds: number) => void>();
    let position = 60;
    const { rerender, result } = renderHook(() => useSkipMarker(), {
      wrapper: ({ children }) => (
        <Wrapper markers={markersOf(INTRO)} position={position} seekExact={seekExact}>{children}</Wrapper>
      ),
    });
    expect(result.current.visible).toBe(true);

    // The click routes through seekExact, never the scrub-bar seek: an
    // out-of-buffer target must re-anchor the session instead of letting
    // hls.js snap to whatever segment exists.
    act(() => result.current.onSkip());
    expect(seekExact).toHaveBeenCalledWith(90);

    // The pill hides immediately, even while the playhead still reports a
    // position inside the window (a re-anchored session lands at the marker
    // end): no repeat-click batching.
    rerender();
    expect(result.current.visible).toBe(false);

    // Once the playhead leaves the window the suppression lifts.
    position = 95;
    rerender();
    expect(result.current.visible).toBe(false);
    position = 60;
    rerender();
    expect(result.current.visible).toBe(true);
  });

  it("hides while the stream is loading/preparing/buffering — a skip needs servable bytes", () => {
    // No servable bytes in these states, so a skip can no-op while the
    // suppression still hides the pill: the pill must not show at all.
    const seekExact = vi.fn<(seconds: number) => void>();
    for (const busy of [{ loading: true }, { preparingStream: true }, { buffering: true }] as const) {
      let streamState: Partial<PlayerContextValue["state"]> = { ...busy };
      const { rerender, result } = renderHook(() => useSkipMarker(), {
        wrapper: ({ children }) => (
          <Wrapper markers={markersOf(INTRO)} position={60} seekExact={seekExact} state={streamState}>
            {children}
          </Wrapper>
        ),
      });
      expect(result.current.visible).toBe(false);

      // The pill returns as soon as the stream is ready — no suppression leak.
      streamState = {};
      rerender();
      expect(result.current.visible).toBe(true);
    }
  });

  it("credits pill is visible from the T-30 heads-up through the credits' end", () => {
    const seekExact = vi.fn<(seconds: number) => void>();
    const toEnd = { ...CREDITS, end_seconds: 2999 };
    let position = 1970; // start − 30
    const { rerender, result } = renderHook(() => useSkipMarker(), {
      wrapper: ({ children }) => (
        <Wrapper markers={markersOf(toEnd)} position={position} seekExact={seekExact}>{children}</Wrapper>
      ),
    });

    // The whole band is one persistent window — no countdown anywhere.
    for (position = 1970; position <= 2999; position += 1) {
      rerender();
      expect(result.current.visible).toBe(true);
      expect(result.current.kind).toBe("credits");
    }
    position = 3000;
    rerender();
    expect(result.current.visible).toBe(false);

    // Skipping from the early heads-up seeks to the credits' end, clamped so
    // `ended` fires and next-up proceeds.
    position = 1980;
    rerender();
    act(() => result.current.onSkip());
    expect(seekExact).toHaveBeenCalledWith(2999.5);
  });
});
