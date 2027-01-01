import { createContext, useContext } from "react";
import type { RefObject } from "react";
import type { components } from "@/types/api";
import type { PlaybackExplanation } from "@/features/player/lib/direct-play";
import type { Chapter } from "@/features/player/lib/chapters";
import type { AudioTrackOption } from "@/features/player/lib/settings-options";
import type { PartyMember, PartySeat } from "@/features/party/lib/party-types";

type ItemResponse = components["schemas"]["ItemResponse"];
type SubtitleResponse = components["schemas"]["SubtitleResponse"];
type PlaybackStateResponse = components["schemas"]["PlaybackStateResponse"];
type TrickplayManifestResponse = components["schemas"]["TrickplayManifestResponse"];
type MarkersResponse = components["schemas"]["MarkersResponse"];

/** Settings drawer tabs; the subtitles affordance opens on its own tab. */
export type SettingsTab = "quality" | "audio" | "subtitles" | "chapters";

/** A quality tier: "Auto" (-1) plus one entry per HLS rendition. */
export interface QualityOption {
  id: string;
  label: string;
  bitrate: string;
  description?: string;
}

/** Maps to hls.js `currentLevel = -1` (auto). */
export const AUTO_QUALITY_ID = "auto";

/** A rendering preference persisted per browser, never server state. */
export interface SubtitleStyle {
  size: "sm" | "md" | "lg";
  color: "white" | "yellow";
  background: "translucent" | "solid" | "none";
  position: "low" | "high";
}

export const DEFAULT_SUBTITLE_STYLE: SubtitleStyle = {
  size: "md",
  color: "white",
  background: "translucent",
  position: "low",
};

/** The player engine's public surface. `PlayerProvider` owns every fetch, the
 *  hls.js lifecycle and position persistence; it mounts at auth-guard level so
 *  the `<video>` and HLS session survive navigation. */
export interface PlayerContextValue {
  item: ItemResponse | null;
  season: components["schemas"]["SeasonDetailResponse"] | null;
  subtitleTracks: SubtitleResponse[];
  audioTracks: AudioTrackOption[];
  activeAudio: string | null;
  trickplay: TrickplayManifestResponse | null;
  /** Precedence-ordered per kind (manual > detection > embedded); `null` while
   *  loading or when markers are unavailable/disabled. */
  markers: MarkersResponse | null;
  /** In start order; empty when the file has none. */
  chapters: Chapter[];
  nextUp: ItemResponse | null;
  nextUpSeason: components["schemas"]["SeasonDetailResponse"] | null;
  /** `undefined` when unprobed, and the card then hides the runtime. */
  nextUpDurationMinutes: number | undefined;
  playbackState: PlaybackStateResponse | null;
  hlsError: boolean;
  shouldOfferResume: boolean;
  /** Continue-watching hint or playback-state fetch; `null` = nothing to resume. */
  resumePosition: number | null;
  qualityLevels: QualityOption[];
  activeQuality: string;
  /** False on direct play and Safari-native HLS, where the quality ladder is
   *  informational only. */
  qualityControllable: boolean;
  /** Whether the HDR/10-bit toggle is offered for this item/client right now. */
  hdrToggleAvailable: boolean;
  /** Whether the current/target HDR session is active. */
  hdrEnabled: boolean;
  /** True while the next HDR/SDR session is warming (toggle disabled). */
  hdrTransitioning: boolean;
  /** Contextual label kind: "hdr" for PQ/HLG sources, "tenbit" for 10-bit SDR. */
  hdrKind: "hdr" | "tenbit";
  videoRef: RefObject<HTMLVideoElement | null>;
  stageRef: RefObject<HTMLDivElement | null>;

  party: PlayerPartyState | null;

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
    episodesOpen: boolean;
    settingsTab: SettingsTab;
    /** Mutually exclusive with settings. */
    chatOpen: boolean;
    nextUpVisible: boolean;
    resumeOpen: boolean;
    autoplayNext: boolean;
    /** Seconds before the next episode auto-plays; 0 = immediately. */
    nextUpWait: number;
    subtitle: string | null;
    /** Seconds; positive = subtitles early. */
    subtitleOffset: number;
    subtitleStyle: SubtitleStyle;
    loading: boolean;
    isHlsReady: boolean;
    /** Mini-player mode: the player is a floating card over the browsable app. */
    isMini: boolean;
    /** Decided from the browser's codec support — users never choose it;
     *  `null` = undecided. */
    playback: PlaybackExplanation | null;
  };

  derived: {
    showChrome: boolean;
  };

  actions: {
    poke: () => void;
    togglePlay: () => void;
    seek: (seconds: number) => void;
    /** Skip-intro/credits seek: always lands AT the marker end, never left to
     *  hls.js's live-window snapping. */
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
    setAudio: (id: string) => void;
    /** Explicit party-only clear of the room's shared burned-in bitmap track. */
    clearPartyBurn: () => void;
    setSubtitleOffset: (seconds: number) => void;
    setSubtitleStyle: (style: SubtitleStyle) => void;
    setQuality: (id: string) => void;
    setHdrEnabled: (enabled: boolean) => void;
    openEpisodes: () => void;
    closeDrawer: () => void;
    setSettingsTab: (tab: SettingsTab) => void;
    setNextUpVisible: (visible: boolean) => void;
    setAutoplayNext: (value: boolean) => void;
    setResumeOpen: (open: boolean) => void;
    resumeFromPosition: (seconds: number) => void;
    refetchHls: () => void;
    dismissError: () => void;
    /** No-op when the item is already active (mini-player restore). */
    open: (itemId: string) => void;
    /** Ends the session unless the mini-player is active, in which case
     *  playback continues in the floating card. */
    leave: () => void;
    closeMini: () => void;
    enterMini: () => void;
    exitMini: () => void;
    /** `itemId` anchors the party's lifecycle: a different item clears party mode. */
    openParty: (itemId: string, partyId: string) => void;
    /** POSTs the departure best-effort, then the caller navigates; no-op
     *  outside party mode. */
    leaveParty: () => Promise<void>;
    /** Confirm-before-leave: runs `afterLeave` once the departure settles either
     *  way. Every party exit goes through this so leaving is always willing. */
    requestPartyLeave: (afterLeave: () => void) => void;
  };
}

export interface PlayerPartyState {
  active: boolean;
  /** Chat hooks key off it; empty only while inactive. */
  id: string;
  /** The overlay chrome only renders while the room is Live. */
  live: boolean;
  /** Empty while the room data is loading. */
  seats: PartySeat[];
  /** null = playing / nobody paused it. */
  pausedBy: PartyMember | null;
  /** Server-authoritative; drives the synced badge. */
  playing: boolean;
  /** Terminal-room copy (evicted / stream_failed): the failure overlay replaces
   *  the generic retry with back-to-title. Null = healthy. */
  failureMessage: string | null;
  retrySync: (() => void) | null;
  /** The server-composed label the lobby and nav also use, so the player can
   *  never read differently from the lobby beside it. */
  itemTitle: string | null;
  /** A transport POST is in flight; the pause card's resume CTA disables to
   *  prevent double intents. */
  controlPending: boolean;
  /** The room session's shared burned-in bitmap track, when one is active. */
  burnedSubtitleTrackId: string | null;
}

/** High-frequency telemetry split out of `PlayerContextValue` so ~4 Hz ticks
 *  re-render only the seek bar and subtitle layer. */
export interface PlayerPositionContextValue {
  /** Content time (media time + session start). */
  position: number;
  /** Probed duration — never the growing window. */
  duration: number;
  /** Content-time buffered edge (media end + session start). */
  buffered: number;
  /** Session start in content seconds. Media-element time is relative to the
   *  session window, so every position read/write is offset by this. */
  sessionStart: number;
  /** Inert while a remux (Direct Stream) is still growing: the file isn't
   *  seekable until the background job finishes. */
  seekingDisabled: boolean;
}

export const PlayerContext = createContext<PlayerContextValue | null>(null);

export const PlayerPositionContext = createContext<PlayerPositionContextValue | null>(null);

/** For per-tick consumers only (seek bar, subtitle layer); everything else
 *  uses `usePlayer()` so it never re-renders on position ticks. */
export function usePlayerPosition(): PlayerPositionContextValue {
  const value = useContext(PlayerPositionContext);
  if (!value) {
    throw new Error("usePlayerPosition must be used within PlayerProvider");
  }
  return value;
}

/** Only valid inside `PlayerProvider`, mounted at auth-guard level so the page
 *  and mini-player share one playback session. */
export function usePlayer(): PlayerContextValue {
  const value = useContext(PlayerContext);
  if (!value) {
    throw new Error("usePlayer must be used within PlayerProvider");
  }
  return value;
}
