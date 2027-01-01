import { useCallback, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from "react";
import type { ReactNode } from "react";
import { useNavigate } from "@tanstack/react-router";
import type HlsType from "hls.js";
import { client } from "@/lib/client";
import {
  explainPlaybackMode,
  type PlaybackExplanation,
  type PlaybackMode,
} from "@/features/player/lib/direct-play";
import { finishAction } from "@/features/player/lib/finish-routing";
import { INITIAL_MEDIA, mediaReducer } from "@/features/player/lib/media-reducer";
import { SESSION_KEEPALIVE_MS, HLS_END_RUNWAY_S } from "@/features/player/lib/player-constants";
import { PARTY_SEEK_HOLD_MS } from "@/features/party/lib/party-constants";

import {
  attemptPlay,
  BASE_LIVE,
  isResumable,
  sessionWindowStart,
  type LiveState,
} from "@/features/player/lib/player-utils";
import { qualityOptionsFromTiers } from "@/features/player/lib/quality-options";
import { clientSupportsHdr } from "@/features/player/lib/hdr-capability";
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
import { useHlsSession, usePlayerData } from "@/features/player/hooks/use-player-data";
import { usePlayerQuality } from "@/features/player/hooks/use-player-quality";
import { usePlayerSession } from "@/features/player/hooks/use-player-session";
import { usePlayerShortcuts } from "@/features/player/hooks/use-player-shortcuts";
import { usePlayerTransport } from "@/features/player/hooks/use-player-transport";
import { usePlayerVolume } from "@/features/player/hooks/use-player-volume";
import { usePlayerPreferences } from "@/features/player/hooks/use-player-preferences";
import { useProbeTimeout } from "@/features/player/hooks/use-probe-timeout";
import { usePlaybackAttach } from "@/features/player/hooks/use-playback-attach";
import { usePositionPersistence } from "@/features/player/hooks/use-position-persistence";
import { useRemuxFinalizePoll } from "@/features/player/hooks/use-remux-finalize";
import { usePartyMode } from "@/features/player/hooks/use-party-mode";
import { useSubtitleState } from "@/features/player/hooks/use-subtitle-state";
import { useVideoEvents } from "@/features/player/hooks/use-video-events";
import { MiniPlayer } from "@/features/player/components/MiniPlayer";
import { MusicTransport } from "@/features/player/components/MusicTransport";
import { MusicPlaybackContext } from "@/features/player/hooks/use-music-playback";
import { useMusicQueue } from "@/features/player/hooks/use-music-queue";
import { useNativeRecovery } from "@/features/player/hooks/use-native-recovery";
import { useAudioRollback, useAudioSelection } from "@/features/player/hooks/use-audio-selection";
import { PlayerShell } from "@/features/player/components/PlayerShell";
import { SubtitleLayer } from "@/features/player/components/SubtitleLayer";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { strings } from "@/lib/strings";
import { usePartyExit } from "@/features/party/hooks/use-party-actions";

const PARTY_BURN_PENDING_TIMEOUT_MS = 5_000;

/**
 * Mounted at the auth-guard level (not the player route) so the `<video>`
 * element and HLS session survive navigation into the mini-player. In HLS mode
 * media time is window-relative, so UI/persisted positions are content time =
 * media time + the session's EFFECTIVE start (the server clamps near-end
 * anchors); direct play's offset is always 0.
 */
export function PlayerProvider({ children, viewerId, notice }: { children: ReactNode; viewerId: string; notice?: ReactNode }) {
  const navigate = useNavigate();
  const [activeItemId, setActiveItemId] = useState("");
  /** Watch-together party id; "" = solo. Cleared when the active item changes. */
  const [partyId, setPartyId] = useState("");
  /** The item the party belongs to — an item change clears party mode, but a
   *  same-commit item+party entry must not be wiped by the per-item reset. */
  const partyItemRef = useRef("");
  /** Requested session start in content seconds; `null` = resume undecided. The
   *  mapping keys on the minted session's effective start, not this request. */
  const [startSeconds, setStartSeconds] = useState<number | null>(null);
  const [isMini, setIsMini] = useState(false);
  const [playback, setPlayback] = useState<PlaybackExplanation | null>(null);
  const mode = playback?.mode ?? null;
  /** Explicit HDR/10-bit mode of the active HLS session (default false = SDR). */
  const [hdrRequested, setHdrRequested] = useState(false);
  /** True while the HDR/SDR re-mint is in flight (toggle disabled). */
  const [hdrTransitioning, setHdrTransitioning] = useState(false);

  const {
    item,
    itemLoading,
    itemError,
    savesOutstanding,
    refetchItem,
    technicalInfo,
    technicalInfoError,
    subtitleTracks,
    trickplay,
    markers,
    chapters,
    nextUp,
    nextUpFetched,
    nextUpDurationMinutes,
    playbackState,
    playbackStateLoading,
    playbackRevision,
    season,
    nextUpSeason,
    savePosition,
  } = usePlayerData(activeItemId, viewerId, partyId.length > 0);

  /* Profile-backed preferences; defaults mirror the registry before the query resolves. */
  const playerPrefs = usePlayerPreferences();
  const { tracks, selected, audioIndex, audioTracks, summary: playbackSummary, choose } =
    useAudioSelection(activeItemId, technicalInfo, !partyId, playback?.reason === "probe_unavailable");
  const {
    subtitle,
    subtitleOffset,
    subtitleStyle,
    setSubtitle: setSubtitleState,
    setSubtitleOffset,
    setSubtitleStyle,
  } = useSubtitleState(activeItemId, subtitleTracks, {
    mode: playerPrefs.subtitleMode,
    preferredLanguage: playerPrefs.preferredLanguage,
    preferForced: playerPrefs.preferForced,
    audioLanguage: selected?.language ?? null,
  });

  const selectedSubtitleTrack = subtitle
    ? subtitleTracks?.find((track) => track.id === subtitle)
    : undefined;
  const burnSubtitleId =
    mode === "hls" &&
    partyId.length === 0 &&
    selectedSubtitleTrack?.burnable === true
      ? selectedSubtitleTrack.id
      : null;
  const { query: {
    data: hlsSessionData,
    isLoading: hlsLoading,
    isError: hlsError,
    isFetching: hlsFetching,
    refetch: refetchHls,
  }, endSession } = useHlsSession(
    activeItemId,
    playbackStateLoading ? null : startSeconds,
    mode,
    partyId.length > 0,
    burnSubtitleId,
    hdrRequested,
    audioIndex,
  );
  // Party mode mints nothing — shadow the stale solo row (its cleanup effect
  // still ends any real solo session when the mint is dropped).
  //
  // A session refetch (re-entry re-mint, error retry, burn-in change) is a
  // re-mint in flight: attaching to the still-cached PREVIOUS session would
  // poll a master.m3u8 whose server-side session may already be gone, so shadow
  // it until the new id lands.
  const hlsSession = partyId.length > 0 || hlsFetching ? undefined : hlsSessionData;

  /** Content-time anchor of the playing window: 0 for direct, requested start
   *  for remux, the minted session's effective start for solo HLS. */
  const windowStartSeconds = sessionWindowStart(mode, startSeconds, hlsSession?.start_seconds);

  const videoRef = useRef<HTMLVideoElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const hlsRef = useRef<HlsType | null>(null);
  /** Live HLS session (id + ladder) read by the smooth-switch wait; synced every render. */
  const hlsSessionRef = useRef<{ sessionId: string; tiers: string[] } | null>(null);

  const liveRef = useRef<LiveState>({ ...BASE_LIVE });
  const unmountRef = useRef({ itemId: "", duration: 0, startSeconds: 0 });
  const positionRef = useRef(0); // media time
  // Absolute content time while a failed element cannot supply a valid clock.
  const recoveryTarget = useRef<number | null>(null);
  /** Media-time length of the transcode window (HLS) or the full duration (direct). */
  const totalDurationRef = useRef(0);
  /** Resume position applied after direct-play metadata arrives. */
  const pendingSeekRef = useRef<number | null>(null);
  const playingRef = useRef(false);
  const wasPlayingRef = useRef(false);
  /** Play once the stream is attachable — set by the resume choice and by far-seeks while playing. */
  const autoPlayRef = useRef(false);
  const recoveriesRef = useRef(0);
  const volumeRef = useRef(70);
  const mutedRef = useRef(false);
  /** True once the user moved the volume — the server default no longer overrides it, and changes are written back. */
  const volumeTouchedRef = useRef(false);
  const appliedPrefVolumeRef = useRef<number | null>(null);
  const lastPersistedVolumeRef = useRef<number | null>(null);
  const setDefaultVolumeRef = useRef(playerPrefs.setDefaultVolume);
  setDefaultVolumeRef.current = playerPrefs.setDefaultVolume;
  /** The user's manual quality choice, or null when none (start at max). */
  const manualLevelRef = useRef<string | null>(null);
  const endSessionRef = useRef<() => void>(() => {});
  const modeRef = useRef<PlaybackMode>(null);
  /** True once a growing remux finalized — seeking is re-enabled and the src re-points at the finalized file. */
  const remuxFinalizedRef = useRef(false);

  // Latest-value snapshot, synced every render; hlsSessionRef is synced below.
  useEffect(() => {
    playingRef.current = playing;
    modeRef.current = mode;
    // Anchored windows only: direct play seeks natively, so its offset is 0 —
    // otherwise a resume would double-count. Solo HLS uses the effective start.
    const offset = windowStartSeconds;
    liveRef.current = {
      itemId: activeItemId,
      startSeconds: offset,
      totalDuration: totalDurationRef.current,
      mediaWindowEnd: liveRef.current.mediaWindowEnd,
      nextUp: nextUp ?? null,
      nextUpFetched,
    };
    unmountRef.current = {
      itemId: activeItemId,
      duration: totalDurationRef.current,
      startSeconds: offset,
    };
    // The event wiring applies volume/mute to a freshly mounted element without subscribing.
    volumeRef.current = volume;
    mutedRef.current = muted;
    remuxFinalizedRef.current = remuxFinalized;
  });

  const [media, dispatch] = useReducer(mediaReducer, playerPrefs.defaultVolume, (seedVolume) => ({
    ...INITIAL_MEDIA,
    volume: seedVolume,
  }));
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
  const rollbackAudio = useAudioRollback(activeItemId, Boolean(videoError || hlsError));

  /* Seed the volume from the profile preference once it loads, until the user overrides it. */
  useEffect(() => {
    if (volumeTouchedRef.current) return;
    if (appliedPrefVolumeRef.current === playerPrefs.defaultVolume) return;
    appliedPrefVolumeRef.current = playerPrefs.defaultVolume;
    volumeRef.current = playerPrefs.defaultVolume;
    dispatch({ type: "volume", volume: playerPrefs.defaultVolume, muted: mutedRef.current });
  }, [playerPrefs.defaultVolume]);

  /* Persist slider changes, debounced; the server value is the source of truth. */
  useEffect(() => {
    if (!volumeTouchedRef.current) return;
    if (lastPersistedVolumeRef.current === volume) return;
    const timeout = window.setTimeout(() => {
      lastPersistedVolumeRef.current = volume;
      setDefaultVolumeRef.current(volume);
    }, 600);
    return () => window.clearTimeout(timeout);
  }, [volume]);

  /* Flush a pending volume write when the page is being unloaded. */
  useEffect(() => {
    const flush = () => {
      if (volumeTouchedRef.current && lastPersistedVolumeRef.current !== volumeRef.current) {
        lastPersistedVolumeRef.current = volumeRef.current;
        setDefaultVolumeRef.current(volumeRef.current);
      }
    };
    window.addEventListener("pagehide", flush);
    return () => window.removeEventListener("pagehide", flush);
  }, []);

  const [qualityLevels, setQualityLevels] = useState<QualityOption[]>([]);
  const [activeQuality, setActiveQuality] = useState(AUTO_QUALITY_ID);
  /** False when playback isn't hls.js-driven (direct or native HLS) — the quality tab disables the ladder. */
  const [qualityControllable, setQualityControllable] = useState(false);

  const [offline, setOffline] = useState(false);
  const [resumeOpen, setResumeOpen] = useState(false);
  /** The position the resume dialog offers; `null` = nothing to resume. */
  const [resumePosition, setResumePosition] = useState<number | null>(null);
  /** Whether a remux session is still growing — gates the seek bar, which needs the finalized file. */
  const [remuxFinalized, setRemuxFinalized] = useState(false);
  /** Bumped on each growing → finalized transition to re-point the src; separate from `remuxFinalized` so a cache-hit play doesn't reload. */
  const [remuxFinalizeTick, setRemuxFinalizeTick] = useState(0);

  const {
    idle,
    activeDrawer,
    settingsTab,
    nextUpVisible,
    autoplayNext,
    openEpisodes,
    closeDrawer,
    setSettingsTab,
    setNextUpVisible,
    setAutoplayNext,
    openSettings,
    openSubtitles,
    closeSettings,
    openChat,
    closeChat,
    poke,
  } = useChromeState({
    blocked: isMini || resumeOpen,
    autoplayNext: playerPrefs.autoplayNext,
    onAutoplayNextChange: playerPrefs.setAutoplayNext,
  });
  // Latest-value ref written during render so handlers need not re-subscribe to `endSession`.
  endSessionRef.current = endSession;

  /* A party is a separate session even when the mini-player has the same item. */
  useEffect(() => {
    autoPlayRef.current = false;
    playingRef.current = false;
    wasPlayingRef.current = false;
    positionRef.current = 0;
    recoveryTarget.current = null;
    recoveriesRef.current = 0;
    pendingSeekRef.current = null;
    manualLevelRef.current = null;
    totalDurationRef.current = 0;
    liveRef.current = { ...BASE_LIVE, itemId: activeItemId };
    setPlayback(null);
    setStartSeconds(null);
    setHdrRequested(false);
    setHdrTransitioning(false);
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
    // A drawer open for the PREVIOUS item must not pop over the next one.
    closeDrawer();
  }, [activeItemId, partyId, setNextUpVisible, closeDrawer]);

  /* Party mode is single-item: cleared in the render phase, not an effect. On
     a same-commit open(item) + openParty(item), the reset effect's closure
     still sees the OLD item and would clear the party we just entered. */
  if (partyItemRef.current !== "" && partyItemRef.current !== activeItemId) {
    partyItemRef.current = "";
    setPartyId("");
  }

  /* Party controller; declared after the per-item reset so a same-commit item+party entry re-anchors after it. */
  const party = usePartyMode({
    partyId,
    itemId: activeItemId,
    videoRef,
    autoPlayRef,
    pendingSeekRef,
    dispatch,
    setStartSeconds,
  });
  const partyActive = party.active;
  const hdrKind: "hdr" | "tenbit" = technicalInfo?.source_hdr ? "hdr" : "tenbit";
  const hdrClientCapable = useMemo(() => {
    const codec = technicalInfo?.hdr_output_codec;
    return (
      technicalInfo?.hdr_output_available === true &&
      codec != null &&
      clientSupportsHdr(codec)
    );
  }, [technicalInfo?.hdr_output_available, technicalInfo?.hdr_output_codec]);
  const hdrToggleAvailable =
    !partyActive &&
    mode === "hls" &&
    hdrClientCapable &&
    Boolean(technicalInfo?.source_hdr || technicalInfo?.high_bit_depth);
  const deliveredMode = partyActive ? undefined : hlsSession?.delivered_mode;
  const hdrDelivered =
    deliveredMode === "hdr10" || deliveredMode === "hlg" || deliveredMode === "sdr10";
  const effectiveHdrEnabled = deliveredMode != null ? hdrDelivered : hdrRequested;
  /** Contextual HDR/10-bit toggle: re-mint the HLS session at the current
   *  position with the new mode. The toggle stays disabled until the new
   *  session lands (a seamless pre-warm is deferred; the default one-session
   *  server cap cannot host two producers at once). */
  const setHdrEnabled = useCallback(
    (enabled: boolean) => {
      if (
        !hdrToggleAvailable ||
        hdrTransitioning ||
        (enabled === hdrRequested && enabled === effectiveHdrEnabled)
      )
        return;
      const video = videoRef.current;
      const { startSeconds: start, totalDuration: total } = liveRef.current;
      const current = (video?.currentTime ?? 0) + start;
      const capped =
        total > 0
          ? Math.min(Math.max(0, current), Math.max(0, total - HLS_END_RUNWAY_S))
          : Math.max(0, current);
      autoPlayRef.current = playingRef.current;
      endSessionRef.current();
      setHdrTransitioning(true);
      dispatch({ type: "position", position: capped });
      pendingSeekRef.current = null;
      setHdrRequested(enabled);
      setStartSeconds(capped);
    },
    [
      hdrToggleAvailable,
      hdrTransitioning,
      hdrRequested,
      effectiveHdrEnabled,
      videoRef,
      liveRef,
      autoPlayRef,
      playingRef,
      endSessionRef,
      dispatch,
      pendingSeekRef,
      setStartSeconds,
    ],
  );

  useEffect(() => {
    if (!hdrTransitioning) return;
    if (hlsSession || hlsError) setHdrTransitioning(false);
  }, [hdrTransitioning, hlsSession, hlsError]);

  /** Party controls are sent to the server; the sent intent is remembered so
   *  the room-state sync does not fight an in-flight subtitle change. */
  const partySendRef = useRef(party.send);
  partySendRef.current = party.send;
  const pendingPartyBurnRef = useRef<{ trackId: string | null } | null>(null);
  const pendingPartyBurnTimeoutRef = useRef<number | null>(null);
  const partyBurnTrackRef = useRef<{ seen: boolean; trackId: string | null }>({
    seen: false,
    trackId: null,
  });
  const partyBurnTrackId = party.session?.subtitle_track_id ?? null;
  const partyHasSession = party.session != null;

  const clearPendingPartyBurn = useCallback(() => {
    pendingPartyBurnRef.current = null;
    if (pendingPartyBurnTimeoutRef.current !== null) {
      window.clearTimeout(pendingPartyBurnTimeoutRef.current);
      pendingPartyBurnTimeoutRef.current = null;
    }
  }, []);

  const queuePartyBurnControl = useCallback((trackId: string | null) => {
    pendingPartyBurnRef.current = { trackId };
    if (pendingPartyBurnTimeoutRef.current !== null) {
      window.clearTimeout(pendingPartyBurnTimeoutRef.current);
    }
    pendingPartyBurnTimeoutRef.current = window.setTimeout(() => {
      pendingPartyBurnRef.current = null;
      pendingPartyBurnTimeoutRef.current = null;
    }, PARTY_BURN_PENDING_TIMEOUT_MS);
    partySendRef.current({ action: "set_subtitle", track_id: trackId });
  }, []);

  /* Changing which bitmap track is burned in needs a fresh HLS session anchored
     at the current content position; Off/text changes keep the session in solo
     mode. In a party the shared room session is re-minted by the server from a
     control, so only that control is sent. */
  const setSubtitle = useCallback(
    (id: string | null) => {
      const previousTrack = subtitle
        ? subtitleTracks?.find((track) => track.id === subtitle)
        : undefined;
      const nextTrack = id ? subtitleTracks?.find((track) => track.id === id) : undefined;
      const nextBurn = nextTrack?.burnable ? nextTrack.id : null;
      const previousBurn = previousTrack?.burnable ? previousTrack.id : null;
      const canBurn = mode === "hls";
      if (partyActive && canBurn) {
        // Only selecting a burnable bitmap changes the shared room session;
        // personal text/Off picks stay local and never clear the room burn.
        if (nextTrack?.burnable) {
          const currentBurn = pendingPartyBurnRef.current
            ? pendingPartyBurnRef.current.trackId
            : partyBurnTrackId;
          if (nextBurn !== currentBurn) {
            queuePartyBurnControl(nextBurn);
          }
        }
      } else if (!partyActive && canBurn) {
        if (previousBurn !== nextBurn) {
          const video = videoRef.current;
          const { startSeconds: start, totalDuration: total } = liveRef.current;
          const current = (video?.currentTime ?? 0) + start;
          const capped =
            total > 0
              ? Math.min(Math.max(0, current), Math.max(0, total - HLS_END_RUNWAY_S))
              : Math.max(0, current);
          autoPlayRef.current = playingRef.current;
          endSessionRef.current();
          dispatch({ type: "position", position: capped });
          pendingSeekRef.current = null;
          setStartSeconds(capped);
        }
      }
      setSubtitleState(id);
    },
    [
      subtitle,
      subtitleTracks,
      mode,
      partyActive,
      partyBurnTrackId,
      queuePartyBurnControl,
      videoRef,
      liveRef,
      autoPlayRef,
      playingRef,
      endSessionRef,
      dispatch,
      pendingSeekRef,
      setStartSeconds,
      setSubtitleState,
    ],
  );

  const clearPartyBurn = useCallback(() => {
    if (!partyActive) return;
    const currentBurn = pendingPartyBurnRef.current
      ? pendingPartyBurnRef.current.trackId
      : partyBurnTrackId;
    if (currentBurn === null) return;
    queuePartyBurnControl(null);
  }, [partyActive, partyBurnTrackId, queuePartyBurnControl]);

  useEffect(
    () => () => {
      if (pendingPartyBurnTimeoutRef.current !== null) {
        window.clearTimeout(pendingPartyBurnTimeoutRef.current);
        pendingPartyBurnTimeoutRef.current = null;
      }
    },
    [],
  );

  /* Server-selected party burn-in is shared: mirror it into the local subtitle
     selection when the room's burn track changes (or clear a previously burned
     bitmap when the room clears it). A local personal pick while the room burn
     stays unchanged must not be overwritten by this sync. */
  useEffect(() => {
    if (!partyActive) {
      clearPendingPartyBurn();
      partyBurnTrackRef.current = { seen: false, trackId: null };
      return;
    }
    if (!partyHasSession) return;
    const pending = pendingPartyBurnRef.current;
    if (pending) {
      if (pending.trackId !== partyBurnTrackId) return;
      clearPendingPartyBurn();
    }
    const sync = partyBurnTrackRef.current;
    const changed = !sync.seen || sync.trackId !== partyBurnTrackId;
    if (!changed) return;
    partyBurnTrackRef.current = { seen: true, trackId: partyBurnTrackId };
    if (partyBurnTrackId) {
      if (subtitle !== partyBurnTrackId) setSubtitleState(partyBurnTrackId);
      return;
    }
    if (!sync.seen) {
      if (selectedSubtitleTrack?.burnable) setSubtitleState(null);
      return;
    }
    if (sync.trackId && subtitle === sync.trackId) {
      setSubtitleState(null);
    }
  }, [
    partyActive,
    partyHasSession,
    partyBurnTrackId,
    subtitle,
    selectedSubtitleTrack?.burnable,
    setSubtitleState,
    clearPendingPartyBurn,
  ]);

  /* Party status is recorded by the server from its authoritative clock; the
     client must not write playback_state in party mode. */
  const { persistNow } = usePositionPersistence({
    recoveryTarget,
    videoRef,
    liveRef,
    positionRef,
    totalDurationRef,
    wasPlayingRef,
    unmountRef,
    savePosition,
    // Any open item gets the pagehide save — direct mode included (endSession no-ops).
    activeItemId,
    enabled: !partyActive,
    endSession,
    playing,
  });

  const openMusicTrack = useCallback((id: string) => {
    if (id !== activeItemId) {
      persistNow();
      endSessionRef.current();
      setStartSeconds(null);
      setActiveItemId(id);
    }
    setIsMini(true);
  }, [activeItemId, persistNow]);
  const { queue: musicQueue, start: startMusic, step: stepMusic, clear: clearMusic } = useMusicQueue(openMusicTrack);

  /* The party detail proved this party belongs to a DIFFERENT item (stale share
     / forged ?party=): drop party state so playback proceeds solo, and reset the
     forced-HLS mode so a direct-play-capable item gets its real decision. */
  if (party.itemMismatch) {
    partyItemRef.current = "";
    setPartyId("");
    setPlayback(null);
  }
  // Tier list memoized per session id: heartbeats carry a fresh `tier_names` array
  // each event, which would tear down hls.js.
  const partyTiers = useMemo(
    () => (partyActive && party.session ? party.session.tier_names : []),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- stable per session
    [partyActive, party.session?.session_id],
  );

  // Live session snapshot for keepalive/manual quality: party session or solo session.
  useEffect(() => {
    hlsSessionRef.current =
      partyActive && party.session
        ? { sessionId: party.session.session_id, tiers: partyTiers }
        : hlsSession
          ? { sessionId: hlsSession.session_id, tiers: hlsSession.active_tiers }
          : null;
  });

  const probeTimedOut = useProbeTimeout(
    technicalInfo?.probe_state === "pending",
    activeItemId,
  );

  /* Direct play when the browser supports the source, HLS otherwise (failed or
     unavailable probe); party mode always uses the room session. */
  useEffect(() => {
    if (!activeItemId || mode !== null) return;
    if (partyActive) {
      setPlayback({ mode: "hls", reason: "party_session" });
      return;
    }
    if (
      technicalInfoError ||
      technicalInfo?.probe_state === "failed" ||
      probeTimedOut ||
      // `ok` without a summary is inconsistent; never wait on it.
      (technicalInfo?.probe_state === "ok" && !technicalInfo.summary)
    ) {
      setPlayback({ mode: "hls", reason: "probe_unavailable" });
      return;
    }
    const summary = playbackSummary;
    if (summary === null) return; // probe still running
    // A native source cannot guarantee a non-primary or ambiguous default.
    const needsMapping = tracks !== undefined &&
      (audioIndex !== tracks[0]?.track_index || tracks.slice(1).some((track) => track.is_default));
    setPlayback(explainPlaybackMode(videoRef.current, summary, needsMapping));
  }, [
    playbackSummary,
    audioIndex,
    tracks,
    activeItemId,
    mode,
    technicalInfo,
    technicalInfoError,
    partyActive,
    probeTimedOut,
  ]);

  /* Resume per resume_behaviour: `ask` opens the dialog, `resume` starts at the
     saved position, `restart` at 0. Only the viewer-bound snapshot is authoritative. */
  useEffect(() => {
    if (!activeItemId || startSeconds !== null) return;
    if (mode === null) return;
    // Party mode never shows the resume dialog: the shared session decides the window.
    if (partyActive) return;
    if (itemLoading || playbackStateLoading) return;
    const position = isResumable(playbackState ?? null) ? playbackState?.position_seconds ?? null : null;

    if (position === null || (musicQueue ? !musicQueue.resume : playerPrefs.resumeBehaviour === "restart")) {
      setResumePosition(null);
      autoPlayRef.current = true;
      setStartSeconds(0);
      return;
    }
    if (musicQueue || playerPrefs.resumeBehaviour === "resume") {
      setResumePosition(null);
      autoPlayRef.current = true;
      pendingSeekRef.current = mode === "remux" ? 0 : mode === "direct" && position > 0 ? position : null;
      setStartSeconds(Math.max(0, position));
      return;
    }
    setResumePosition(position);
    setResumeOpen(true);
  }, [
    activeItemId,
    startSeconds,
    mode,
    itemLoading,
    playbackStateLoading,
    playbackState,
    partyActive,
    playerPrefs.resumeBehaviour,
    musicQueue,
  ]);

  // The attach/keepalive source: party's shared session in party mode, the solo session otherwise.
  const hlsUrl = partyActive ? party.hlsUrl : (hlsSession?.master_playlist_url ?? null);
  const hlsSessionId = partyActive ? (party.session?.session_id ?? undefined) : hlsSession?.session_id;
  const isHlsReady = Boolean(hlsUrl);
  const shouldOfferResume = resumePosition != null;

  /* Seed the quality list from the session's tiers immediately — hls.js only
     reports parsed levels once the master playlist loads; option ids line up
     with level indices. */
  const sessionTiers = partyActive ? partyTiers : hlsSession?.active_tiers;
  useEffect(() => {
    if (!sessionTiers || sessionTiers.length === 0) return;
    setQualityLevels(qualityOptionsFromTiers(sessionTiers));
  }, [sessionTiers]);

  /* The seek-bar total is the probed session duration, never the growing
     transcode window; without it every position save is skipped. Falls back to
     the technical summary when the session can't report one. */
  useEffect(() => {
    // Party mode carries the duration on the party detail; solo sessions report it directly.
    const total = partyActive ? party.durationSeconds : (hlsSession?.duration_seconds ?? 0);
    if (total > 0) {
      totalDurationRef.current = total;
      dispatch({ type: "duration", duration: total });
      return;
    }
    const probed = technicalInfo?.summary?.duration_seconds;
    if (probed != null && probed > 0) {
      totalDurationRef.current = probed;
      dispatch({ type: "duration", duration: probed });
    }
  }, [partyActive, party.durationSeconds, hlsSession, technicalInfo]);

  const switchToHls = useCallback((target: number) => {
    // The failed source's media clock becomes the new content anchor.
    // Clear the relative position before the next pause/persistence tick.
    positionRef.current = 0;
    recoveryTarget.current = target;
    pendingSeekRef.current = null;
    autoPlayRef.current = true;
    dispatch({ type: "play" });
    dispatch({ type: "position", position: target });
    setStartSeconds(target);
    setPlayback({ mode: "hls", reason: "playback_error" });
  }, []);
  const {
    onNativeError, toggleFailedSource, retryNativeSource, seekFailedSource, finalizeFailedSource,
  } = useNativeRecovery({
    recoveryTarget,
    itemId: activeItemId, mode, enabled: !partyActive && !musicQueue,
    startSeconds, remuxFinalizeTick, videoRef, autoPlayRef, playingRef, pendingSeekRef, positionRef, dispatch, switchToHls,
  });

  const setAudio = useCallback((id: string) => {
    const next = tracks?.find((track) => String(track.track_index) === id);
    if (!next || next.track_index === audioIndex ||
        !playback || !playbackSummary || partyActive || musicQueue || hdrTransitioning) return;
    const nativeSeek = playback.mode === "hls" ? null : pendingSeekRef.current;
    const current = recoveryTarget.current ??
      (nativeSeek ?? videoRef.current?.currentTime ?? positionRef.current) + liveRef.current.startSeconds;
    const wasPlaying = recoveryTarget.current !== null ? autoPlayRef.current : playingRef.current;
    const replace = (index: number | undefined, plan: PlaybackExplanation, target: number, play: boolean) => {
      endSessionRef.current();
      autoPlayRef.current = play;
      recoveryTarget.current = target;
      positionRef.current = 0;
      pendingSeekRef.current = plan.mode === "direct" ? target : plan.mode === "hls" ? null : 0;
      setRemuxFinalized(false);
      remuxFinalizedRef.current = false;
      recoveriesRef.current = 0;
      setStartSeconds(target);
      setPlayback(plan);
      choose(index);
      dispatch({ type: "dismissError" });
      dispatch({ type: "position", position: target });
    };
    rollbackAudio.current ??= () => replace(audioIndex, playback, recoveryTarget.current ?? current, autoPlayRef.current);
    const plan = playback.mode === "hls" ? playback : explainPlaybackMode(
      videoRef.current, { ...playbackSummary, audio_codec: next.codec }, true,
    );
    replace(next.track_index, plan, current, wasPlaying);
  }, [audioIndex, tracks, playback, playbackSummary, partyActive, musicQueue, hdrTransitioning, choose, rollbackAudio]);

  /* A growing remux plays immediately; once the job finishes the server flips
     the URL to Range serving and the src re-points at the finalized file. */
  useRemuxFinalizePoll({
    active: mode === "remux" && !remuxFinalized,
    itemId: activeItemId,
    summary: playbackSummary,
    audioIndex,
    startSeconds,
    onFinalize: (wasGrowing) => {
      setRemuxFinalized(true);
      if (!wasGrowing) return; // cache-hit: the src is already the finalized file
      // The swap reloads the src: park position and playing state so onCanPlay restores both.
      const recovery = finalizeFailedSource();
      const anchor = startSeconds ?? 0;
      // The finalized file cannot seek behind its anchor. Reopen there if
      // the viewer sought backwards while the growing source was unavailable.
      if (recovery && recovery.position < anchor) {
        setRemuxFinalized(false);
        setStartSeconds(recovery.position);
      }
      pendingSeekRef.current = recovery ? Math.max(0, recovery.position - anchor) : positionRef.current;
      autoPlayRef.current = recovery?.play ?? playingRef.current;
      setRemuxFinalizeTick((tick) => tick + 1);
    },
  });

  /* Attach playback: direct (native + Range) or HLS (lazy transcode), once the resume choice and mode are decided. */
  usePlaybackAttach({
    rollbackAudio,
    recoveryTarget,
    positionRef,
    playbackSync: playbackRevision !== undefined,
    videoRef,
    hlsRef,
    activeItemId,
    mode,
    startSeconds: playbackStateLoading ? null : startSeconds,
    windowStartSeconds,
    setStartSeconds,
    hlsUrl,
    // The manifest-ready poll keys on this session id, so a party re-mint re-attaches.
    sessionId: hlsSessionId,
    summary: playbackSummary,
    audioIndex,
    tiers: partyActive ? partyTiers : hlsSession?.active_tiers,
    manualLevelRef,
    recoveriesRef,
    autoPlayRef,
    dispatch,
    setQualityLevels,
    setQualityControllable,
    remuxFinalizeTick,
    remuxFinalizedRef,
  });

  /* Keep the session dir warm while open (also in the mini-player): the server
     kills an idle transcode, and a paused player stops requesting segments. */
  useEffect(() => {
    if (!hlsUrl) return;
    const interval = setInterval(() => {
      if (playingRef.current) return; // hls.js playlist polls keep it warm
      // The body is irrelevant — the request itself refreshes the idle timer.
      const session = hlsSessionRef.current;
      if (!session) return;
      void client.streaming.hls.path
        .get(session.sessionId, "master.m3u8", { cache: "no-store", parseAs: "text" })
        .catch(() => {
          // Session ended.
        });
    }, SESSION_KEEPALIVE_MS);
    return () => clearInterval(interval);
  }, [hlsUrl]);

  /* `<video>` event wiring; the element exists only while an item is active and handlers read refs. */
  /* Optimistic party-seek hold: a far seek re-mints server-side and its
     transport only arrives once the new window has a segment, so the scrubber
     would sit on the old position. These refs pin it at the click target until
     the element lands (checked on every timeupdate) or the hold expires. */
  const partySeekHoldRef = useRef<number | null>(null);
  const partySeekHoldUntilRef = useRef(0);

  /* Post-play finish routing: honour on_finish when nothing follows; party mode
     is excluded because its shared transport owns the end. Refs keep a preference
     change from re-wiring the media listeners. */
  const finishBehaviourRef = useRef(playerPrefs.onFinish);
  const finishItemRef = useRef(activeItemId);
  const finishPartyRef = useRef(partyActive);
  finishBehaviourRef.current = playerPrefs.onFinish;
  finishItemRef.current = activeItemId;
  finishPartyRef.current = partyActive;
  const handleFinished = useCallback(() => {
    if (musicQueue) {
      stepMusic(1, finishItemRef.current);
      return;
    }
    const action = finishAction(finishBehaviourRef.current, {
      party: finishPartyRef.current,
      hasItem: finishItemRef.current.length > 0,
    });
    if (action === "home") {
      void navigate({ to: "/" });
    } else if (action === "details") {
      void navigate({ to: "/item/$id", params: { id: finishItemRef.current } });
    }
  }, [navigate, musicQueue, stepMusic]);

  // A failed manual switch has a known working source, even while paused.
  const handleNativeError = useCallback(
    () => rollbackAudio.current === null && onNativeError(),
    [rollbackAudio, onNativeError],
  );
  useVideoEvents({
    recoveryTarget,
    onNativeError: handleNativeError,
    onPlaybackStart: savePosition.begin,
    videoRef,
    activeItemId,
    persistPosition: savePosition.mutate,
    persistPositionEnabled: !partyActive,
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
    onFinished: handleFinished,
    seekHoldRef: partySeekHoldRef,
    seekHoldUntilRef: partySeekHoldUntilRef,
  });

  /* Offline overlay from browser online/offline events; other network failures surface through error paths. */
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
    const onChange = () => dispatch({ type: "fullscreen", isFullscreen: Boolean(document.fullscreenElement) });
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, [dispatch]);

  const { togglePlay: toggleMedia, seek, seekExact, seekBy, replay, forward, toggleFullscreen } = usePlayerTransport({
    recoveryTarget,
    seekFailedSource,
    videoRef,
    stageRef,
    liveRef,
    modeRef,
    endSessionRef,
    autoPlayRef,
    playingRef,
    pendingSeekRef,
    finalizedRef: remuxFinalizedRef,
    setRemuxFinalized,
    restart: savePosition.restart,
    setStartSeconds,
    dispatch,
  });
  const {
    setVolume: setVolumeRaw,
    toggleMute,
    changeVolume: changeVolumeRaw,
  } = usePlayerVolume({
    videoRef,
    volumeRef,
    dispatch,
  });
  /* Mark user interaction so the preference seed stops overriding and the debounced write-back runs. */
  const setVolume = useCallback(
    (value: number) => {
      volumeTouchedRef.current = true;
      setVolumeRaw(value);
    },
    [setVolumeRaw],
  );
  const changeVolume = useCallback(
    (delta: number) => {
      volumeTouchedRef.current = true;
      changeVolumeRaw(delta);
    },
    [changeVolumeRaw],
  );
  const { setQuality } = usePlayerQuality({
    hlsRef,
    hlsSessionRef,
    manualLevelRef,
    videoRef,
    setActiveQuality,
  });
  const { resumeFromPosition, dismissError, open, close, leave, enterMini, exitMini } = usePlayerSession({
    isMini,
    activeItemId,
    setIsMini,
    setActiveItemId,
    closeDrawer,
    setResumeOpen,
    setStartSeconds,
    dispatch,
    persistNow,
    endSessionRef,
    autoPlayRef,
    pendingSeekRef,
    mode,
    fallbackToHls: retryNativeSource,
    refetchHls,
  });

  /* In party mode transport actions are control intents sent to the server, whose
     broadcast drives the element; wrapping here covers controls, skip pills and
     shortcuts at once. Send/play state are refs so the callbacks stay stable. */
  const partyPlayingRef = useRef(party.transport?.playing ?? false);
  partyPlayingRef.current = party.transport?.playing ?? false;
  // This block only arms the hold refs declared above (useVideoEvents reads them).
  const partyTogglePlay = useCallback(() => {
    const roomPlaying = partyPlayingRef.current;
    // Follow ROOM state for the intent, but LOCAL state first: if the room plays
    // while this element is paused, the click means "start MY playback" — a pause
    // would stop the room for everyone.
    if (roomPlaying && !playingRef.current) {
      const video = videoRef.current;
      if (video)
        void attemptPlay(video)?.catch(() => {
          // Still blocked — the play overlay retries on the next click.
        });
      return;
    }
    partySendRef.current({ action: roomPlaying ? "pause" : "play" });
  }, []);
  const sendPartySeek = useCallback(
    (contentSeconds: number) => {
      const { totalDuration: total } = liveRef.current;
      // Cap the target to leave HLS_END_RUNWAY_S: a re-mint in the final second
      // produces no segments and stalls the whole room.
      const ceiling = total > 0 ? Math.max(0, total - HLS_END_RUNWAY_S) : total;
      const target = Math.max(0, Math.min(contentSeconds, ceiling || contentSeconds));
      partySendRef.current({ action: "seek", position: target });
      dispatch({ type: "position", position: target });
      partySeekHoldRef.current = target;
      partySeekHoldUntilRef.current = performance.now() + PARTY_SEEK_HOLD_MS;
    },
    [liveRef, dispatch],
  );
  const partySeek = useCallback((contentSeconds: number) => sendPartySeek(contentSeconds), [sendPartySeek]);
  const partySeekBy = useCallback(
    (delta: number) => {
      const video = videoRef.current;
      const { startSeconds: start, totalDuration: total } = liveRef.current;
      const current = (video?.currentTime ?? 0) + start;
      const target = total > 0 ? Math.max(0, Math.min(total, current + delta)) : Math.max(0, current + delta);
      sendPartySeek(target);
    },
    [videoRef, liveRef, sendPartySeek],
  );
  const partyReplay = useCallback(() => partySeekBy(-10), [partySeekBy]);
  const partyForward = useCallback(() => partySeekBy(10), [partySeekBy]);
  const toggleCurrentSource = () => {
    const video = videoRef.current;
    if ((modeRef.current === "hls" || pendingSeekRef.current !== null) && recoveryTarget.current !== null) {
      // load() pauses the unloaded element. Until attachment, toggle the
      // pending start instead of calling play() on that empty element.
      autoPlayRef.current = !autoPlayRef.current;
      dispatch({ type: autoPlayRef.current ? "play" : "pause" });
      return;
    }
    if (video?.paused) {
      // Capture the previous viewing before marking a restart, so even a
      // fenced writer can carry replay intent through late discovery.
      savePosition.resume();
    }
    if (toggleFailedSource()) return;
    if (video?.paused) {
      // Replaying the element alone would repeat only the old window's tail.
      // Let the new source start playback once it is ready.
      if (video.ended && liveRef.current.startSeconds > 0) {
        seekExact(0);
        autoPlayRef.current = true;
        return;
      }
      // Element zero on a reminted stream is the window start, not a replay.
      if (video.ended || video.currentTime + liveRef.current.startSeconds === 0) {
        savePosition.restart(false);
      }
    }
    toggleMedia();
  };
  // Keep the gesture stable as discovery supplies the writer and source.
  const toggleRef = useRef(toggleCurrentSource);
  useLayoutEffect(() => { toggleRef.current = toggleCurrentSource; });
  const togglePlay = useCallback(() => toggleRef.current(), []);
  const togglePlayAction = partyActive ? partyTogglePlay : togglePlay;
  const seekAction = partyActive ? partySeek : seek;
  const seekExactAction = partyActive ? partySeek : seekExact;
  const seekByAction = partyActive ? partySeekBy : seekBy;
  const replayAction = partyActive ? partyReplay : replay;
  const forwardAction = partyActive ? partyForward : forward;

  /* Leaving a party is confirmed: chrome Back/Close and the mini close open the
     dialog; departure fires only on Leave, through `leaveParty`, which
     navigates even when the POST fails. */
  const partyActiveRef = useRef(false);
  const partyLeaveAfterRef = useRef<() => void>(() => {});
  const { leaveParty, leaving } = usePartyExit();
  partyActiveRef.current = party.active;

  const [partyLeaveOpen, setPartyLeaveOpen] = useState(false);

  const openPartyLeaveConfirm = useCallback((afterLeave: () => void) => {
    partyLeaveAfterRef.current = afterLeave;
    setPartyLeaveOpen(true);
  }, []);
  const cancelPartyLeave = useCallback(() => {
    if (leaving) return; // the departure POST is in flight — no half-cancel
    partyLeaveAfterRef.current = () => {};
    setPartyLeaveOpen(false);
  }, [leaving]);
  const confirmPartyLeave = useCallback(() => {
    const afterLeave = partyLeaveAfterRef.current;
    void leaveParty(partyId, () => {
      partyLeaveAfterRef.current = () => {};
      setPartyLeaveOpen(false);
      afterLeave();
    });
  }, [leaveParty, partyId]);

  // The mini-player's close in party mode is a leave, so it routes through the same confirm.
  const requestCloseMini = useCallback(() => {
    if (partyActiveRef.current && !party.failureMessage) {
      openPartyLeaveConfirm(close);
      return;
    }
    clearMusic();
    close();
  }, [openPartyLeaveConfirm, close, clearMusic, party.failureMessage]);

  const openVideo = useCallback((itemId: string) => {
    clearMusic();
    open(itemId);
  }, [clearMusic, open]);

  const playMusic = useCallback((trackIds: readonly string[], index: number, resume = false) => {
    const start = () => {
      // A room may be playing the same item. Leave it before reusing the
      // transport, so the solo queue never sends commands to the shared session.
      if (partyActiveRef.current) {
        partyItemRef.current = "";
        setPartyId("");
        setPlayback(null);
        setStartSeconds(null);
      }
      startMusic(trackIds, index, resume);
      if (trackIds[index] === activeItemId && !playing && !partyActiveRef.current) togglePlay();
    };
    if (partyActiveRef.current) openPartyLeaveConfirm(start);
    else start();
  }, [activeItemId, openPartyLeaveConfirm, playing, startMusic, togglePlay]);

  const musicPlayback = useMemo(() => ({
    play: playMusic,
    activeId: musicQueue ? activeItemId : null,
    activeTrack: musicQueue && item?.id === activeItemId ? item : null,
    playing: musicQueue !== null && playing,
    toggle: togglePlay,
  }), [playMusic, musicQueue, activeItemId, item, playing, togglePlay]);

  /* A direct load/refresh onto a room still in its Lobby has nothing to attach
     to: close this player session and land in the lobby. */
  useEffect(() => {
    if (!partyActive || party.state !== "lobby") return;
    close();
    void navigate({ to: "/party/$id", params: { id: partyId } });
  }, [partyActive, party.state, partyId, close, navigate]);

  /* Keyboard shortcuts + Escape fallback, active only while an item is open so
     Space/arrows scroll the page otherwise. */
  usePlayerShortcuts(
    {
      togglePlay: togglePlayAction,
      seekBy: seekByAction,
      changeVolume,
      toggleMute,
      toggleFullscreen,
      togglePip: enterMini,
      closeOverlays: () => {
        if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
      },
      skip: () => skipActionRef.current?.(),
    },
    activeItemId.length > 0 && !musicQueue,
  );

  const loading =
    itemLoading ||
    hlsLoading ||
    (partyActive
      ? // Party mode: nothing to render until the room's session arrives.
        activeItemId.length > 0 && party.session == null
      : !itemError && activeItemId.length > 0 && startSeconds === null && playbackStateLoading);
  const settingsOpen = activeDrawer === "settings";
  const episodesOpen = activeDrawer === "episodes" && !partyActive && !!season && item?.episode_number != null;
  const chatOpen = activeDrawer === "chat" && partyActive && party.state === "live" && !!partyId;
  const drawerOpen = settingsOpen || episodesOpen || chatOpen;
  const showChrome = drawerOpen || !idle || !playing;

  // Window anchor for content time: 0 direct, effective start HLS, requested start remux.
  const sessionStart = windowStartSeconds;

  /* Position ticks live in their own context so the ~4 Hz updates re-render only the seek bar and subtitles. */
  const positionValue = useMemo(
    () => ({
      position,
      buffered,
      duration,
      sessionStart,
      // The seek bar is inert while a remux grows — the file isn't seekable yet.
      seekingDisabled: mode === "remux" && !remuxFinalized,
    }),
    [position, buffered, duration, sessionStart, mode, remuxFinalized],
  );

  /* The party slice is read into discrete locals: the controller object's per-render
     identity must not be a memo dependency. */
  const partyState = party.state;
  const partySeats = party.seats;
  const partyPausedBy = party.pausedBy;
  const partyPlaying = party.transport?.playing ?? false;
  const partyFailureMessage = party.failureMessage;
  const retryPartySync = party.retrySync;
  const partyItemTitle = party.itemTitle;
  const partyControlPending = party.controlPending;

  const value = useMemo<PlayerContextValue>(
    () => ({
      item: item ?? null,
      season: season ?? null,
      subtitleTracks: subtitleTracks ?? [],
      audioTracks,
      activeAudio: audioIndex === undefined ? null : String(audioIndex),
      trickplay: trickplay ?? null,
      markers: markers ?? null,
      chapters,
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
      hdrToggleAvailable,
      hdrEnabled: effectiveHdrEnabled,
      hdrTransitioning,
      hdrKind,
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
        videoError: savesOutstanding ? strings.player.syncPending : itemError ? strings.player.streamError : videoError,
        episodesOpen,
        settingsOpen,
        settingsTab,
        chatOpen,
        nextUpVisible,
        resumeOpen,
        autoplayNext,
        nextUpWait: playerPrefs.nextUpWait,
        subtitle,
        subtitleOffset,
        subtitleStyle,
        loading,
        isHlsReady,
        isMini,
        playback,
      },
      derived: { showChrome },
      party: partyActive
        ? {
            active: true,
            id: partyId,
            live: partyState === "live",
            seats: partySeats,
            pausedBy: partyPausedBy,
            playing: partyPlaying,
            failureMessage: partyFailureMessage,
            retrySync: retryPartySync,
            itemTitle: partyItemTitle,
            controlPending: partyControlPending,
            burnedSubtitleTrackId: partyBurnTrackId,
          }
        : null,
      actions: {
        poke,
        togglePlay: togglePlayAction,
        seek: seekAction,
        seekExact: seekExactAction,
        seekBy: seekByAction,
        replay: replayAction,
        forward: forwardAction,
        setVolume,
        changeVolume,
        toggleMute,
        toggleFullscreen,
        togglePip: enterMini,
        openSettings,
        openSubtitles,
        closeSettings,
        openChat,
        closeChat,
        setSubtitle,
        setAudio,
        clearPartyBurn,
        setSubtitleOffset,
        setSubtitleStyle,
        setQuality,
        setHdrEnabled,
        openEpisodes,
        closeDrawer,
        setSettingsTab,
        setNextUpVisible,
        setAutoplayNext,
        setResumeOpen,
        resumeFromPosition,
        refetchHls: () => {
          void refetchHls();
        },
        dismissError: itemError ? () => void refetchItem() : dismissError,
        open: openVideo,
        leave,
        closeMini: requestCloseMini,
        enterMini,
        exitMini,
        openParty: (itemId: string, id: string) => {
          // The party belongs to `itemId`; pin it so the render-phase reset
          // doesn't clear the party set in the same commit as the item.
          partyItemRef.current = itemId;
          setPartyId(id);
        },
        leaveParty: async () => {
          await leaveParty(partyId);
        },
        requestPartyLeave: openPartyLeaveConfirm,
      },
    }),
    [
      item, season, subtitleTracks, trickplay, nextUp, nextUpSeason, playbackState,
      audioTracks, audioIndex, setAudio,
      nextUpDurationMinutes, markers,
      hlsError, shouldOfferResume, resumePosition, qualityLevels, activeQuality,
      qualityControllable, hdrToggleAvailable, effectiveHdrEnabled,
      hdrTransitioning, hdrKind, setHdrEnabled,
      playing, volume, muted, isFullscreen,
      buffering, preparingStream, offline, idle, videoError, itemError, savesOutstanding, refetchItem, settingsOpen,
      openEpisodes, episodesOpen, settingsTab, chatOpen, nextUpVisible, resumeOpen, autoplayNext, playerPrefs.nextUpWait, subtitle,
      subtitleOffset, subtitleStyle, loading, isHlsReady, isMini, playback, chapters, showChrome, poke,
      togglePlayAction, seekAction, seekExactAction, seekByAction, replayAction, forwardAction,
      setVolume, changeVolume,
      toggleMute, toggleFullscreen, enterMini, openSettings, openSubtitles,
      closeSettings, openChat, closeChat, setSubtitle, setSubtitleOffset, setSubtitleStyle, setQuality, closeDrawer,
      setSettingsTab, setNextUpVisible, setAutoplayNext, setResumeOpen,
      resumeFromPosition, refetchHls, dismissError, openVideo, leave, requestCloseMini, exitMini,
      openPartyLeaveConfirm,
      leaveParty,
      // Discrete party-slice values, NOT the controller object (per-render identity).
      partyId,
      partyActive, partyState, partySeats, partyPausedBy, partyPlaying,
      partyFailureMessage, retryPartySync, partyItemTitle, partyControlPending,
      partyBurnTrackId, clearPartyBurn,
    ],
  );

  /* The WebVTT layer only fetches text tracks: a burned-in bitmap track is
     already in the video, and a forced text track still displays while off. */
  const effectiveSubtitleId = selectedSubtitleTrack?.servable
    ? selectedSubtitleTrack.id
    : subtitle == null
      ? (subtitleTracks?.find((track) => track.forced && track.servable)?.id ?? null)
      : null;

  // Fullscreen only displays descendants of the stage. Keep notices outside
  // the compact transports so they never cover the mini-player controls.
  const noticeInStage = activeItemId.length > 0 && !isMini && !musicQueue;

  /* Stage: video + chrome (page mode) or the mini card, rendered at the auth-guard
     level so it survives navigation. `poke` lives here because the chrome root is
     pointer-transparent. */
  return (
    <PlayerPositionContext.Provider value={positionValue}>
      <PlayerContext.Provider value={value}>
        <MusicPlaybackContext.Provider value={musicPlayback}>{children}</MusicPlaybackContext.Provider>
        {activeItemId.length > 0 && (
          <div
            ref={stageRef}
            role="presentation"
            data-testid="player-stage"
            className={cn(
              "fixed bg-black transition-inline-end duration-300",
              musicQueue
                ? "music-transport-stage z-50 overflow-hidden rounded-xl"
                : isMini
                ? "bottom-4 end-4 z-50 aspect-video w-mini-player max-w-mini-player overflow-hidden rounded-xl border border-outline-variant shadow-2xl"
                : drawerOpen
                  ? "inset-y-0 start-0 end-[min(20rem,100vw)] z-40"
                  : "inset-0 z-40",
            )}
            onMouseMove={poke}
            onMouseDown={poke}
            onKeyDown={poke}
          >
            {/* eslint-disable-next-line jsx-a11y/media-has-caption -- captions render through SubtitleLayer, not native tracks */}
            <video
              ref={videoRef}
              data-testid="player-video"
              className={musicQueue ? "pointer-events-none absolute size-px opacity-0" : "h-full w-full object-contain"}
              aria-hidden={musicQueue ? true : undefined}
              playsInline
              onClick={togglePlayAction}
              onDoubleClick={toggleFullscreen}
            />
            {musicQueue ? (
              <MusicTransport
                item={item ?? null}
                playing={playing}
                error={Boolean(itemError || videoError || hlsError)}
                previous={musicQueue.index > 0 ? () => { stepMusic(-1); } : undefined}
                next={musicQueue.index + 1 < musicQueue.trackIds.length ? () => { stepMusic(1); } : undefined}
                onToggle={togglePlay}
                onRetry={itemError ? () => void refetchItem() : dismissError}
                onClose={requestCloseMini}
              />
            ) : (
              <>
                <SubtitleLayer itemId={activeItemId} trackId={effectiveSubtitleId} offset={subtitleOffset} />
                {isMini ? <MiniPlayer /> : <PlayerShell />}
              </>
            )}
            {noticeInStage && notice}
          </div>
        )}
        {!noticeInStage && notice}
        {/* Confirm-before-leave, shared by the chrome exits and the mini-player close. */}
        <ConfirmDialog
          open={partyLeaveOpen}
          onOpenChange={(open) => {
            if (!open) cancelPartyLeave();
          }}
          title={strings.party.leaveConfirmTitle}
          description={strings.party.leaveConfirmBody}
          confirmLabel={strings.party.leave}
          busyLabel={strings.party.leaving}
          busy={leaving}
          onConfirm={confirmPartyLeave}
        />
      </PlayerContext.Provider>
    </PlayerPositionContext.Provider>
  );
}
