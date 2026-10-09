import { createContext, useContext } from "react";
import type { RefObject } from "react";
import type { components } from "@/types/api";
import type { PlaybackMode, PlaybackReason } from "@/features/player/lib/direct-play";
import type { Chapter } from "@/features/player/lib/chapters";
import type { PartyMember, PartySeat } from "@/features/party/lib/party-types";

type ItemResponse = components["schemas"]["ItemResponse"];
type SubtitleResponse = components["schemas"]["SubtitleResponse"];
type PlaybackStateResponse = components["schemas"]["PlaybackStateResponse"];
type TrickplayManifestResponse = components["schemas"]["TrickplayManifestResponse"];
type MarkersResponse = components["schemas"]["MarkersResponse"];

/** The settings drawer's tabs — the subtitles affordance opens on its own tab. */
export type SettingsTab = "quality" | "audio" | "subtitles" | "chapters";

/** A selectable quality tier — "Auto" (-1) plus one entry per HLS rendition. */
export interface QualityOption {
  id: string;
  label: string;
  bitrate: string;
  description?: string;
}

/** The quality option id that maps to hls.js `currentLevel = -1` (auto). */
export const AUTO_QUALITY_ID = "auto";

/** Subtitle appearance options (settings → subtitles → style). A rendering
 *  preference persisted locally per browser — never server state. */
export interface SubtitleStyle {
  size: "sm" | "md" | "lg";
  color: "white" | "yellow";
  background: "translucent" | "solid" | "none";
  /** How high above the bottom edge the cues sit. */
  position: "low" | "high";
}

export const DEFAULT_SUBTITLE_STYLE: SubtitleStyle = {
  size: "md",
  color: "white",
  background: "translucent",
  position: "low",
};

/**
 * Playback context — the whole player engine lives in `PlayerProvider`
 * (mounted at the auth-guard level, so the `<video>` element and the HLS
 * session survive navigation between the player page and the rest of the
 * app). `usePlayer()` is the consumer hook; the provider owns every data
 * fetch, the hls.js lifecycle, position persistence, and the UI state the
 * chrome components consume.
 */
export interface PlayerContextValue {
  /* ---- Data ---- */
  item: ItemResponse | null;
  season: components["schemas"]["SeasonDetailResponse"] | null;
  subtitleTracks: SubtitleResponse[];
  trickplay: TrickplayManifestResponse | null;
  /** Skip intro/credits markers, precedence-ordered per kind (manual > detection >
   *  embedded). `null` while loading or when markers are unavailable/disabled. */
  markers: MarkersResponse | null;
  /** Embedded chapters for the current item, in start order (empty when the
   *  file has none). */
  chapters: Chapter[];
  nextUp: ItemResponse | null;
  nextUpSeason: components["schemas"]["SeasonDetailResponse"] | null;
  /** Runtime in minutes of the next-up item (probed) — `undefined` when
   *  unknown; the up-next card hides the runtime then. */
  nextUpDurationMinutes: number | undefined;
  playbackState: PlaybackStateResponse | null;
  hlsError: boolean;
  shouldOfferResume: boolean;
  /** The position the resume dialog offers (continue-watching launch hint or
   *  the playback-state fetch); `null` = nothing to resume. */
  resumePosition: number | null;
  qualityLevels: QualityOption[];
  activeQuality: string;
  /** Whether hls.js drives playback — false on direct and Safari-native HLS,
   *  where the quality ladder is informational, not interactive. */
  qualityControllable: boolean;
  videoRef: RefObject<HTMLVideoElement | null>;
  stageRef: RefObject<HTMLDivElement | null>;

  /* ---- Party mode ---- */
  party: PlayerPartyState | null;

  /* ---- State ---- */
  state: {
    playing: boolean;
    volume: number;
    muted: boolean;
    isFullscreen: boolean;
    buffering: boolean;
    preparingStream: boolean;
    offline: boolean;
    idle: boolean;
    videoError: string | null;
    settingsOpen: boolean;
    settingsTab: SettingsTab;
    /** The party chat drawer is open (mutually exclusive with settings). */
    chatOpen: boolean;
    nextUpVisible: boolean;
    resumeOpen: boolean;
    autoplayNext: boolean;
    /** Seconds to wait before the next episode auto-plays; 0 = immediately. */
    nextUpWait: number;
    subtitle: string | null;
    /** Manual subtitle sync offset in seconds (positive = subtitles early). */
    subtitleOffset: number;
    /** Subtitle appearance — size/color/background/height (per-browser pref). */
    subtitleStyle: SubtitleStyle;
    loading: boolean;
    isHlsReady: boolean;
    /** Mini-player mode: the whole player is a floating card the user can
     *  browse over; the player page is left behind. */
    isMini: boolean;
    /** How this item is being played — decided under the hood from the
     *  browser's codec support; users never choose it. `null` = undecided. */
    mode: PlaybackMode;
    /** Why it plays that way; `null` while undecided. */
    modeReason: PlaybackReason | null;
  };

  /* ---- Derived ---- */
  derived: {
    showChrome: boolean;
  };

  /* ---- Actions ---- */
  actions: {
    poke: () => void;
    togglePlay: () => void;
    seek: (seconds: number) => void;
    /** The skip-intro/credits seek: deterministic — always lands AT
     *  the marker end in one click, never left to hls.js's live-window
     *  snapping. See usePlayerTransport. */
    seekExact: (seconds: number) => void;
    seekBy: (delta: number) => void;
    replay: () => void;
    forward: () => void;
    setVolume: (value: number) => void;
    changeVolume: (delta: number) => void;
    toggleMute: () => void;
    toggleFullscreen: () => void;
    togglePip: () => void;
    openSettings: () => void;
    openSubtitles: () => void;
    closeSettings: () => void;
    openChat: () => void;
    closeChat: () => void;
    setSubtitle: (id: string | null) => void;
    setSubtitleOffset: (seconds: number) => void;
    setSubtitleStyle: (style: SubtitleStyle) => void;
    setQuality: (id: string) => void;
    setSettingsOpen: (open: boolean) => void;
    setSettingsTab: (tab: SettingsTab) => void;
    setNextUpVisible: (visible: boolean) => void;
    setAutoplayNext: (value: boolean) => void;
    setResumeOpen: (open: boolean) => void;
    resumeFromPosition: (seconds: number) => void;
    refetchHls: () => void;
    dismissError: () => void;
    /** Open the player for an item (called by the player page on mount).
     *  No-op when the item is already active (mini-player restore). */
    open: (itemId: string) => void;
    /** Leave the player page: end the session unless the mini-player is
     *  active, in which case playback continues in the floating card. */
    leave: () => void;
    /** Close the mini-player (end the session and clear state). */
    closeMini: () => void;
    /** Minimize the whole player into the floating card. */
    enterMini: () => void;
    /** Restore the mini-player back to the full player page. */
    exitMini: () => void;
    /** Enter watch-together mode (called by the player page when `?party=` is
     *  present). `itemId` anchors the party's lifecycle: a different item
     *  clears party mode. */
    openParty: (itemId: string, partyId: string) => void;
    /** Explicit leave: POST the departure best-effort, then the caller
     *  navigates. No-op outside party mode. */
    leaveParty: () => Promise<void>;
    /** Confirm-before-leave: show the leave dialog, then run `afterLeave` after
     *  the departure settles — success or failure. Every exit from a party
     *  surface (chrome Back/Close, mini-player close) goes through this so
     *  leaving is always a willing action. */
    requestPartyLeave: (afterLeave: () => void) => void;
  };
}

/** Party-mode state the chrome consumes (overlay + failure views). */
export interface PlayerPartyState {
  active: boolean;
  /** The room id — chat hooks key off it (empty only while inactive). */
  id: string;
  /** The room is Live — the overlay chrome only renders while live. */
  live: boolean;
  /** Seat stack (avatar list). Empty while the room data is loading. */
  seats: PartySeat[];
  /** Who paused the room, or null (playing / not paused by anyone). */
  pausedBy: PartyMember | null;
  /** Server-authoritative play state (drives the synced badge). */
  playing: boolean;
  /** Terminal-room copy (evicted / stream_failed): the failure overlay
   *  replaces the generic retry with a back-to-title action. Null = healthy. */
  failureMessage: string | null;
  /** The party's server-composed display label (`party.item_title` —
   *  `party_item_label` in the service), the single title source the lobby
   *  and nav use. The top bar adopts it while the room is active so the
   *  player can never read differently from the lobby beside it. */
  itemTitle: string | null;
  /** A transport-control POST (play/pause/seek intent) is in flight — the
   *  pause card's resume CTA disables while it is (no double intents). */
  controlPending: boolean;
}

/**
 * The player's high-frequency playback telemetry, split out of
 * `PlayerContextValue` so the ~4 Hz position ticks re-render only the seek
 * bar and the subtitle layer — every other chrome consumer subscribes to
 * `usePlayer()` and stays out of the tick path.
 */
export interface PlayerPositionContextValue {
  /** Content-time position (media time + session start). */
  position: number;
  /** Content-time total (probed duration) — never the growing window. */
  duration: number;
  /** Content-time buffered edge (media buffered end + session start). */
  buffered: number;
  /** The current session's start offset in content seconds (0 = from the
   *  beginning). Media-element time is relative to the session window, so
   *  every position read/write is offset by this. */
  sessionStart: number;
  /** Whether the seek bar is inert: true while a remux (Direct Stream) is
   *  still growing — the file isn't seekable until the background job
   *  finishes (WI-5 v2), so scrubbing is disabled with a "~1 min" hint. */
  seekingDisabled: boolean;
}

export const PlayerContext = createContext<PlayerContextValue | null>(null);

export const PlayerPositionContext = createContext<PlayerPositionContextValue | null>(null);

/**
 * Consume the player's high-frequency playback telemetry. Only components
 * that need per-tick values (the seek bar via PlayerControls, the subtitle
 * layer) should call this — everything else uses `usePlayer()` so it never
 * re-renders on position ticks.
 */
export function usePlayerPosition(): PlayerPositionContextValue {
  const value = useContext(PlayerPositionContext);
  if (!value) {
    throw new Error("usePlayerPosition must be used within PlayerProvider");
  }
  return value;
}

/**
 * Consume the player engine. Only valid inside `PlayerProvider` — the
 * provider is mounted at the auth-guard level so the player page and the
 * mini-player share one playback session.
 */
export function usePlayer(): PlayerContextValue {
  const value = useContext(PlayerContext);
  if (!value) {
    throw new Error("usePlayer must be used within PlayerProvider");
  }
  return value;
}
