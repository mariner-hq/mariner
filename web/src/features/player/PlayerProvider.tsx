import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import type { ReactNode } from "react";
import { useNavigate } from "@tanstack/react-router";
import { useQueryClient } from "@tanstack/react-query";
import type HlsType from "hls.js";
import { client } from "@/lib/client";
import { clientSessionId } from "@/features/player/lib/client-session";
import {
  explainPlaybackMode,
  type PlaybackExplanation,
  type PlaybackMode,
} from "@/features/player/lib/direct-play";
import { finishAction } from "@/features/player/lib/finish-routing";
import { INITIAL_MEDIA, mediaReducer } from "@/features/player/lib/media-reducer";
import { SESSION_KEEPALIVE_MS, HLS_END_RUNWAY_S, PROBE_DECISION_GRACE_MS } from "@/features/player/lib/player-constants";
import { PARTY_SEEK_HOLD_MS } from "@/features/party/lib/party-constants";

import {
  attemptPlay,
  BASE_LIVE,
  isResumable,
  sessionWindowStart,
  type LiveState,
} from "@/features/player/lib/player-utils";
import { takePlaybackLaunch } from "@/features/player/lib/playback-launch";
import { qualityOptionsFromTiers } from "@/features/player/lib/quality-options";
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
import { usePlayerData } from "@/features/player/hooks/use-player-data";
import { usePlayerQuality } from "@/features/player/hooks/use-player-quality";
import { usePlayerSession } from "@/features/player/hooks/use-player-session";
import { usePlayerShortcuts } from "@/features/player/hooks/use-player-shortcuts";
import { usePlayerTransport } from "@/features/player/hooks/use-player-transport";
import { usePlayerVolume } from "@/features/player/hooks/use-player-volume";
import { usePlayerPreferences } from "@/features/player/hooks/use-player-preferences";
import { usePlaybackAttach } from "@/features/player/hooks/use-playback-attach";
import { usePositionPersistence } from "@/features/player/hooks/use-position-persistence";
import { useRemuxFinalizePoll } from "@/features/player/hooks/use-remux-finalize";
import { usePartyMode } from "@/features/player/hooks/use-party-mode";
import { useSubtitleState } from "@/features/player/hooks/use-subtitle-state";
import { useVideoEvents } from "@/features/player/hooks/use-video-events";
import { MiniPlayer } from "@/features/player/components/MiniPlayer";
import { PlayerShell } from "@/features/player/components/PlayerShell";
import { SubtitleLayer } from "@/features/player/components/SubtitleLayer";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { strings } from "@/lib/strings";
import { usePartyExit } from "@/features/party/hooks/use-party-actions";

/* ------------------------------------------------------------------ */
/*  Provider */
/* ------------------------------------------------------------------ */

/**
 * The player's playback orchestrator: owns every data fetch,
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
 * UI shows or persists is content time = media time + the window's anchor —
 * the minted session's EFFECTIVE start (the server clamps/backs off a
 * near-end request to where real video exists, so the requested anchor can
 * overshoot the true end); in direct mode the window offset is always 0.
 */
export function PlayerProvider({ children }: { children: ReactNode }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [activeItemId, setActiveItemId] = useState("");
  /** Watch-together mode: the id of the party whose shared session
   *  this player attaches to; "" = solo playback. Set by the player page
   *  (`?party=`), cleared when the active item changes. */
  const [partyId, setPartyId] = useState("");
  /** The item a party mode belongs to — an item change must clear party mode
   *  (parties are single-item), but a same-commit item+party entry must not
   *  be wiped by the per-item reset effect. */
  const partyItemRef = useRef("");
  /** The requested session start offset in content seconds; `null` = not
   *  decided yet (the resume dialog is still up, no playback has been
   *  started). This is what the server is ASKED to anchor at — the media↔
   *  content mapping keys on the minted session's effective start instead
   *  (see `windowStartSeconds` below), which agrees with the request except
   *  when a near-end anchor was clamped/backed off. */
  const [startSeconds, setStartSeconds] = useState<number | null>(null);
  const [isMini, setIsMini] = useState(false);
  /** How this item plays and why — one source of truth, decided from the
   *  browser's codec support. `null` = undecided. */
  const [playback, setPlayback] = useState<PlaybackExplanation | null>(null);
  const mode = playback?.mode ?? null;

  /* ---- Server data ---- */
  const {
    item,
    itemLoading,
    technicalInfo,
    technicalInfoError,
    refetchTechnicalInfo,
    hlsSession,
    hlsLoading,
    hlsError,
    refetchHls,
    subtitleTracks,
    trickplay,
    markers,
    chapters,
    nextUp,
    nextUpFetched,
    nextUpDurationMinutes,
    playbackState,
    playbackStateLoading,
    season,
    nextUpSeason,
    savePosition,
  } = usePlayerData(activeItemId, startSeconds, mode, partyId.length > 0);

  /** The playing window's content-time anchor (media 0 == this content
   *  position) — every media↔content mapping keys on it. Direct play seeks
   *  natively (0); remux anchors at the requested start (its URL carries
   *  it); solo HLS adopts the minted session's EFFECTIVE start once it
   *  exists — the server clamps/backs off a near-end request (skip credits,
   *  scrub into the final seconds) to where real video still exists, and
   *  mapping against the requested anchor would run the counter past the
   *  true end. Party mode feeds the room's shared anchor through
   *  `startSeconds` already (its solo session is shadowed above). */
  const windowStartSeconds = sessionWindowStart(mode, startSeconds, hlsSession?.start_seconds);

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
  /* Profile-backed preferences. Read from the shared preferences
     query; defaults mirror the registry so the player is correct before the
     query resolves. */
  const playerPrefs = usePlayerPreferences();
  /** True once the user has moved the volume — the server default no longer
   *  overrides it, and slider changes are written back. */
  const volumeTouchedRef = useRef(false);
  const appliedPrefVolumeRef = useRef<number | null>(null);
  const lastPersistedVolumeRef = useRef<number | null>(null);
  const setDefaultVolumeRef = useRef(playerPrefs.setDefaultVolume);
  setDefaultVolumeRef.current = playerPrefs.setDefaultVolume;
  /** The user's manual quality choice, or null when none (start at max). */
  const manualLevelRef = useRef<string | null>(null);
  const endSessionRef = useRef<() => void>(() => {});
  const modeRef = useRef<PlaybackMode>(null);
  /** True once a growing remux (Direct Stream, WI-5 v2) became finalized —
   *  native seeking is re-enabled and the src is re-pointed at the finalized
   *  file. Synced every render for the transport/attach effects. */
  const remuxFinalizedRef = useRef(false);

  // Keep the latest-value snapshot in sync every render. (The live HLS
  // session snapshot — hlsSessionRef — is synced below, after the party
  // controller exists: party mode must feed the PARTY session into it.)
  useEffect(() => {
    playingRef.current = playing;
    modeRef.current = mode;
    // The content-time offset only applies to session windows (media time is
    // relative to the window start). Direct play seeks natively — media time
    // IS content time — so the offset is always 0 there; otherwise a direct
    // resume at 754s would double-count every position and inflate the
    // duration by the resume offset. Remux (Direct Stream, WI-5 v2) and HLS
    // are ANCHORED windows — media 0 = content `windowStartSeconds` — so
    // they carry the window anchor (0 for a full play, i.e. identical to
    // v1). For solo HLS the anchor is the session's EFFECTIVE start: the
    // server clamps/backs off near-end requests, and the requested start
    // would overshoot the window the element actually plays.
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
    // The video event-wiring effect applies the current volume/mute to a
    // freshly mounted element without subscribing to volume/muted state
    // changes (those flow through setVolume/onVolumeChange directly).
    volumeRef.current = volume;
    mutedRef.current = muted;
    remuxFinalizedRef.current = remuxFinalized;
  });

  /* ---- Media state (driven by <video> events via the reducer) ---- */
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

  /* Seed the volume from the profile preference once it loads, until the user
     overrides it. The reducer's lazy init covers the already-cached case. */
  useEffect(() => {
    if (volumeTouchedRef.current) return;
    if (appliedPrefVolumeRef.current === playerPrefs.defaultVolume) return;
    appliedPrefVolumeRef.current = playerPrefs.defaultVolume;
    volumeRef.current = playerPrefs.defaultVolume;
    dispatch({ type: "volume", volume: playerPrefs.defaultVolume, muted: mutedRef.current });
  }, [playerPrefs.defaultVolume]);

  /* Persist slider changes, debounced. The server value is the source of
     truth; there is no localStorage mirror. */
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

  /* ---- Quality selector (from the parsed HLS renditions) ---- */
  const [qualityLevels, setQualityLevels] = useState<QualityOption[]>([]);
  const [activeQuality, setActiveQuality] = useState(AUTO_QUALITY_ID);
  /** False when playback isn't hls.js-driven (direct, or Safari's native HLS)
   *  — the quality tab disables the ladder then instead of showing controls
   *  that can't act. Set by the attach effect when the playback path decides. */
  const [qualityControllable, setQualityControllable] = useState(false);

  /* ---- UI state ---- */
  const [offline, setOffline] = useState(false);
  const [resumeOpen, setResumeOpen] = useState(false);
  /** The position the resume dialog offers — from a continue-watching launch
   *  hint or the playback-state fetch; `null` = nothing to resume. */
  const [resumePosition, setResumePosition] = useState<number | null>(null);
  /** Whether a remux session is still growing (Direct Stream, WI-5 v2).
   *  False for direct/HLS and for finalized/cache-hit remux — it gates the
   *  seek bar (seeking needs the finalized file). */
  const [remuxFinalized, setRemuxFinalized] = useState(false);
  /** Monotonic bump on each real growing → finalized transition — re-runs the
   *  attach effect so the src is re-pointed at the finalized file. Kept
   *  separate from `remuxFinalized`: a cache-hit play finalizes too, and its
   *  src is already correct (no reload blip). */
  const [remuxFinalizeTick, setRemuxFinalizeTick] = useState(0);

  /* ---- Sub-hooks: chrome overlay UI, subtitles, position persistence,
     media wiring and playback attach. ---- */
  const {
    idle,
    settingsOpen,
    settingsTab,
    chatOpen,
    nextUpVisible,
    autoplayNext,
    setSettingsOpen,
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
    autoplayNext: playerPrefs.autoplayNext,
    onAutoplayNextChange: playerPrefs.setAutoplayNext,
  });
  const { subtitle, subtitleOffset, subtitleStyle, setSubtitle, setSubtitleOffset, setSubtitleStyle } =
    useSubtitleState(activeItemId, subtitleTracks, {
      mode: playerPrefs.subtitleMode,
      preferredLanguage: playerPrefs.preferredLanguage,
      preferForced: playerPrefs.preferForced,
      // The primary audio track's language drives `foreign_audio` mode.
      audioLanguage: technicalInfo?.audio_tracks[0]?.language?.toLowerCase() ?? null,
    });

  /* ---- End the server-side session when the player is closed. The server
     keeps transcoding (and holding a transcode slot) until the session is
     explicitly ended, so an abandoned player would block playback for other
     clients. `endSession` fires on session replacement (re-mint / new item),
     provider unmount (refresh/close, where React cleanup does not run), and
     explicit close. ---- */
  const endSession = useCallback(() => {
    if (!hlsSession) return;
    void client.streaming.hls.deleteById
      .delete(
        hlsSession.session_id,
        // Detach THIS tab's reader from the shared producer (R3c): closing
        // one tab must not cancel a producer another tab still watches.
        { client_session_id: clientSessionId() },
        { keepalive: true },
      )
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
    // Any open item gets the pagehide save — direct mode included (no HLS
    // session to end; `endSession` no-ops there).
    itemActive: activeItemId.length > 0,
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
    setPlayback(null);
    setStartSeconds(null);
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
    // A drawer open for the PREVIOUS item must not pop over the next one
    // (settings and chat are per-session chrome).
    closeSettings();
    closeChat();
  }, [activeItemId, setNextUpVisible, closeSettings, closeChat]);

  /* ---- Party mode is single-item: drop it the moment the active item moves
     on. This is a render-phase state adjustment, NOT a reset-effect block —
     the reset effect runs with the render's OWN activeItemId closure, and on
     the commit where open(item) + openParty(item, party) land together the
     child page effect has already pinned partyItemRef to the NEW item while
     the parent effect would still compare against the OLD one (clearing the
     party we just entered). The render-phase check sees the latest item. */
  if (partyItemRef.current !== "" && partyItemRef.current !== activeItemId) {
    partyItemRef.current = "";
    setPartyId("");
  }

  /* ---- Party-mode controller: the server-authoritative room.
     Declared after the per-item reset so a same-commit item+party entry
     applies after the reset (the controller re-anchors startSeconds etc.). */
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

  /* ---- Coherence guard (gauntlet L13): the party detail proved the party
     belongs to a DIFFERENT item than the one playing (stale share / forged
     ?party=). The controller already went inactive — clear the party state
     so playback proceeds solo. Render-phase adjustment, same as the
     per-item reset above: both are conditional and settle (the party id
     empties, the mismatch clears). Mode is reset too — it was forced to HLS
     while the party detail was loading, and a direct-play-capable item must
     get its real (direct) decision instead of transcoding the whole film. */
  if (party.itemMismatch) {
    partyItemRef.current = "";
    setPartyId("");
    setPlayback(null);
  }
  // The party session's window is the attach anchor. The tier list is
  // memoized per session id: the 1 Hz transport heartbeats carry a fresh
  // `tier_names` array identity every event, and feeding that to the attach
  // effect would tear down hls.js every second.
  const partyTiers = useMemo(
    () => (partyActive && party.session ? party.session.tier_names : []),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- stable per session
    [partyActive, party.session?.session_id],
  );

  // The live session snapshot (keepalive + manual-quality reapply): the
  // party's shared session in party mode, the minted solo session otherwise.
  useEffect(() => {
    hlsSessionRef.current =
      partyActive && party.session
        ? { sessionId: party.session.session_id, tiers: partyTiers }
        : hlsSession
          ? { sessionId: hlsSession.session_id, tiers: hlsSession.active_tiers }
          : null;
  });

  /* ---- Playback-mode decision: direct play when the browser supports the
     source's container+codecs, HLS (transcode) otherwise. Under the hood —
     users never see it. Fall back to HLS when probing fails. Party mode is
     ALWAYS the shared HLS session: no codec decision, no direct play (the
     room streams one server-owned session). ---- */
  useEffect(() => {
    if (!activeItemId || mode !== null) return;
    if (partyActive) {
      setPlayback({ mode: "hls", reason: "party_session" });
      return;
    }
    if (technicalInfoError) {
      setPlayback({ mode: "hls", reason: "probe_unavailable" });
      return;
    }
    const summary = technicalInfo?.summary ?? null;
    if (summary === null) return; // probe still running
    setPlayback(explainPlaybackMode(videoRef.current, summary));
  }, [activeItemId, mode, technicalInfo, technicalInfoError, partyActive]);

  /* ---- A null summary must not strand playback: the probe may be slow, and
     an unprobeable file never reports one at all. After the grace period,
     transcode (always available) unless a decision already landed, and
     refetch once so a replay or the detail page sees a finished probe. ---- */
  useEffect(() => {
    if (!activeItemId) return;
    const timer = setTimeout(() => {
      if (modeRef.current !== null) return;
      setPlayback({ mode: "hls", reason: "probe_unavailable" });
      void refetchTechnicalInfo();
    }, PROBE_DECISION_GRACE_MS);
    return () => clearTimeout(timer);
  }, [activeItemId, refetchTechnicalInfo]);

  /* ---- Resume decision: honour the profile's resume_behaviour. `ask` (the
     default) shows the dialog before playback starts, so the server transcodes
     the right part from the start (or the direct-play element seeks straight
     to it). `resume` starts at the saved position directly; `restart` starts
     at 0. A continue-watching launch carries the position already — prefer it
     over the separate state fetch, which can disagree with the list (stale
     cache / row just re-written). The decision waits for the playback mode:
     the seek target depends on it (direct = content position, anchored
     remux/HLS = window start). ---- */
  useEffect(() => {
    if (!activeItemId || startSeconds !== null) return;
    if (mode === null) return;
    // Party mode never shows the resume dialog: the room's shared session
    // decides the window (the controller sets startSeconds from the party
    // session) and every member lands at the party position together.
    if (partyActive) return;
    if (itemLoading || playbackStateLoading) return;
    const launch = takePlaybackLaunch(activeItemId);
    let position: number | null = null;
    if (launch && launch.positionSeconds > 0) {
      position = launch.positionSeconds;
    } else if (isResumable(playbackState ?? null)) {
      position = playbackState?.position_seconds ?? 0;
    }

    if (position === null || playerPrefs.resumeBehaviour === "restart") {
      setResumePosition(null);
      autoPlayRef.current = true;
      setStartSeconds(0);
      return;
    }
    if (playerPrefs.resumeBehaviour === "resume") {
      setResumePosition(null);
      autoPlayRef.current = true;
      // `0` = start of the anchored window (remux/HLS); `null` = no seek —
      // only direct play parks a real content position.
      pendingSeekRef.current = mode === "direct" ? (position > 0 ? position : null) : 0;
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
  ]);

  // The attach/keepalive source: the party's shared session in party mode
  // (master URL + session id), the minted solo session otherwise. Party
  // sessions change only on a server-side re-mint (new id → new URL).
  const hlsUrl = partyActive ? party.hlsUrl : (hlsSession?.master_playlist_url ?? null);
  const hlsSessionId = partyActive ? (party.session?.session_id ?? undefined) : hlsSession?.session_id;
  const isHlsReady = Boolean(hlsUrl);
  const shouldOfferResume = resumePosition != null;

  /* ---- Quality list: seed it from the session's active tiers the moment
     the session exists — hls.js only reports parsed levels once the master
     playlist loads (a second or two later). The ladder order matches the
     master variant order, so option ids line up with hls.js level indices.
     Party mode seeds from the party session's tier names (same ladder). */
  const sessionTiers = partyActive ? partyTiers : hlsSession?.active_tiers;
  useEffect(() => {
    if (!sessionTiers || sessionTiers.length === 0) return;
    setQualityLevels(qualityOptionsFromTiers(sessionTiers));
  }, [sessionTiers]);

  /* ---- The seek-bar/timer total is the probed duration from the session
     response (never the growing transcode window). Without this the total
     stays 0 and the seek bar is inert (`total <= 0` disables its handlers).
     Direct play has no session: onDurationChange supplies the real total.
     When the session can't report one (item not probed server-side, or the
     response raced the probe), fall back to the technical summary the player
     already fetched — without a total, every position save is skipped and
     the item never reaches continue watching. ---- */
  useEffect(() => {
    // Party mode: the probed duration rides on the party detail (the mint
    // response carries it server-side); solo sessions report it directly.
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

  /* ---- Remux finalize (WI-5 v2): a growing remux plays immediately; once
     the background job finishes, the server flips the same URL to Range
     serving. A cache-hit play finalizes on the first poll (seeking is
     re-enabled, no reload needed); a real growing → finalized transition also
     re-points the video at the finalized file, restoring the media position
     through the pendingSeek machinery. ---- */
  useRemuxFinalizePoll({
    active: mode === "remux" && !remuxFinalized,
    itemId: activeItemId,
    summary: technicalInfo?.summary ?? null,
    startSeconds,
    onFinalize: (wasGrowing) => {
      setRemuxFinalized(true);
      if (!wasGrowing) return; // cache-hit: the src is already the finalized file
      // The swap reloads the src: park the current media position and the
      // playing state — onCanPlay restores both (the anchored file has the
      // same media↔content mapping, so the same media time = the same spot).
      pendingSeekRef.current = positionRef.current;
      autoPlayRef.current = playingRef.current;
      setRemuxFinalizeTick((tick) => tick + 1);
    },
  });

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
    // Party mode: the session id the manifest-ready poll keys on is the
    // party's shared session — a re-mint (new id) re-runs this effect and
    // re-attaches to the new master exactly like a solo re-anchor.
    sessionId: hlsSessionId,
    summary: technicalInfo?.summary ?? null,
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

  /* ---- Keep the session dir warm while the page is open (also in the
     mini-player). The server kills a transcode whose session dir goes idle;
     a paused player stops requesting segments once its buffer is full, so a
     periodic HEAD keeps the session alive. HLS mode only. During ACTIVE
     playback hls.js polls playlists itself (touching the session dir
     server-side), so the keepalive is redundant then (sonic L17). ---- */
  useEffect(() => {
    if (!hlsUrl) return;
    const interval = setInterval(() => {
      if (playingRef.current) return; // hls.js playlist polls keep it warm
      // Warm the session dir server-side through the generated client
      // . The body is irrelevant — the request itself refreshes the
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
  /* ---- Optimistic party-seek hold: the server timeline is
     authoritative and the element is only moved by its transports, but a FAR
     seek re-mints server-side — the transport arrives only once the new
     window's first segment exists, which used to leave the scrubber on the
     old position until then (solo re-anchors instantly). These refs pin the
     position state at the click target until the element lands;
     useVideoEvents consults them on every timeupdate. Live until
     `partySeekHoldUntilRef` (set by sendPartySeek in the party block below).
     Declared here because useVideoEvents consumes them. ---- */
  const partySeekHoldRef = useRef<number | null>(null);
  const partySeekHoldUntilRef = useRef(0);

  /* ---- Post-play finish routing: when playback ends with no next
     episode (a movie or the last episode), honour the profile's on_finish
     preference. Party mode is excluded — a room is single-item and its shared
     transport owns the end. The latest values are primitive refs assigned
     during render so a preference change never re-wires the media listeners
     (useVideoEvents consumes the callback through its own ref). ---- */
  const finishBehaviourRef = useRef(playerPrefs.onFinish);
  const finishItemRef = useRef(activeItemId);
  const finishPartyRef = useRef(partyActive);
  finishBehaviourRef.current = playerPrefs.onFinish;
  finishItemRef.current = activeItemId;
  finishPartyRef.current = partyActive;
  const handleFinished = useCallback(() => {
    const action = finishAction(finishBehaviourRef.current, {
      party: finishPartyRef.current,
      hasItem: finishItemRef.current.length > 0,
    });
    if (action === "home") {
      void navigate({ to: "/" });
    } else if (action === "details") {
      void navigate({ to: "/item/$id", params: { id: finishItemRef.current } });
    }
  }, [navigate]);

  useVideoEvents({
    videoRef,
    activeItemId,
    persistPosition: savePosition.mutate,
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

  /* ---- Offline overlay: browser `online`/`offline` events flip the
     connection-lost state (network failures without a browser offline event
     surface through the error paths instead). ---- */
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
    const onChange = () => dispatch({ type: "fullscreen", isFullscreen: Boolean(document.fullscreenElement) });
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, [dispatch]);

  /* ---- Actions (wrapping the <video> + hls.js APIs, split by concern —
     ). ---- */
  const { togglePlay, seek, seekExact, seekBy, replay, forward, toggleFullscreen } = usePlayerTransport({
    videoRef,
    stageRef,
    liveRef,
    modeRef,
    endSessionRef,
    autoPlayRef,
    playingRef,
    pendingSeekRef,
    finalizedRef: remuxFinalizedRef,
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
  /* Mark user interaction so the preference seed stops overriding, and so
     the debounced write-back kicks in. */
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
  /** Retry fallback: a failed direct/remux attempt re-mints through the
   *  transcode pipeline, which always works. */
  const fallbackToHls = useCallback(
    () => setPlayback({ mode: "hls", reason: "playback_error" }),
    [],
  );

  const { resumeFromPosition, dismissError, open, close, leave, enterMini, exitMini } = usePlayerSession({
    isMini,
    setIsMini,
    setActiveItemId,
    setSettingsOpen,
    setResumeOpen,
    setStartSeconds,
    dispatch,
    persistNow,
    endSessionRef,
    autoPlayRef,
    pendingSeekRef,
    mode,
    fallbackToHls,
    refetchHls,
  });

  /* ---- Party-mode transport routing: while party mode is active,
     local transport actions are CONTROL INTENTS — the server timeline is
     authoritative and its broadcast drives the element (use-party-mode). The
     wrapper at this action layer covers the controls, the skip pills
     (seekExact), and the keyboard shortcuts at once; it is deliberately NOT
     applied to the element directly (no local seeks). Send/play state are
     read through refs (mid-render assignment, same pattern as endSessionRef
     above) so these callbacks stay referentially stable across room events
     and the context value keeps its identity across the ~4 Hz position
     ticks. ---- */
  const partySendRef = useRef(party.send);
  const partyPlayingRef = useRef(party.transport?.playing ?? false);
  partySendRef.current = party.send;
  partyPlayingRef.current = party.transport?.playing ?? false;
  // Optimistic party-seek feedback — the position hold refs live above
  // (useVideoEvents consumes them); this block only arms them per seek.
  const partyTogglePlay = useCallback(() => {
    const roomPlaying = partyPlayingRef.current;
    // The intent follows ROOM state, but the visible control reflects the
    // LOCAL element: when the room plays while this element is genuinely
    // paused (an autoplay-blocked live join, or an attach that has not
    // started), the click means "start MY playback" — sending a pause would
    // stop the whole room for everyone. Only a playing element sends the
    // room-wide pause.
    if (roomPlaying && !playingRef.current) {
      const video = videoRef.current;
      if (video)
        void attemptPlay(video)?.catch(() => {
          // Autoplay still blocked — the play overlay retries on the next
          // click through the same path.
        });
      return;
    }
    partySendRef.current({ action: roomPlaying ? "pause" : "play" });
  }, []);
  const sendPartySeek = useCallback(
    (contentSeconds: number) => {
      const { totalDuration: total } = liveRef.current;
      // Party parity with solo far-seeks (HLS_END_RUNWAY_S): a re-mint
      // anchored in the very last second of content produces no segments
      // and stalls the whole room at loading — cap the target so the tail
      // always has runway and plays out to `ended`.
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
  const togglePlayAction = partyActive ? partyTogglePlay : togglePlay;
  const seekAction = partyActive ? partySeek : seek;
  const seekExactAction = partyActive ? partySeek : seekExact;
  const seekByAction = partyActive ? partySeekBy : seekBy;
  const replayAction = partyActive ? partyReplay : replay;
  const forwardAction = partyActive ? partyForward : forward;

  /* ---- Confirm-before-leave: leaving a party is a deliberately confirmed
     action — chrome Back/Close and the mini-player's close open the dialog,
     and the departure fires only on its Leave button. Every exit leaves
     through `leaveParty`, which navigates even when the POST fails. ---- */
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

  // The mini-player's close stops watching — in party mode that IS a leave,
  // so it routes through the same confirm; solo playback closes straight
  // away. (A terminal room has nothing to leave: close directly.)
  const requestCloseMini = useCallback(() => {
    if (partyActiveRef.current && !party.failureMessage) {
      openPartyLeaveConfirm(close);
      return;
    }
    close();
  }, [openPartyLeaveConfirm, close, party.failureMessage]);

  /* ---- Party URL guard: a direct load/refresh onto a room that is still in
     its Lobby (Start not pressed yet) has nothing to attach to — close this
     player session and land in the lobby (member or not; the lobby shows the
     ready room or Join). The pre-party player that hosted the party already
     unmounted on its way to the lobby, so this only fires on the raced direct
     load. ---- */
  useEffect(() => {
    if (!partyActive || party.state !== "lobby") return;
    close();
    void navigate({ to: "/party/$id", params: { id: partyId } });
  }, [partyActive, party.state, partyId, close, navigate]);

  /* ---- Keyboard shortcuts (design 07 P7.1) + Escape fallback. Active only
     while an item is open — with nothing playing, Space/arrows must scroll
     the page natively (the provider is mounted app-wide, ). ---- */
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
    activeItemId.length > 0,
  );

  const loading =
    itemLoading ||
    hlsLoading ||
    (partyActive
      ? // Party mode: nothing to render until the room's session arrives.
        activeItemId.length > 0 && party.session == null
      : activeItemId.length > 0 && startSeconds === null && playbackStateLoading);
  const showChrome = !idle || !playing;

  // The content-time anchor of the playing window (direct play seeks
  // natively — its "window" is the whole file, so the buffered region
  // always starts at 0; HLS and anchored remux (WI-5 v2) windows start at
  // the window anchor — the effective start for HLS, the requested start
  // for remux).
  const sessionStart = windowStartSeconds;

  /* ---- High-frequency playback telemetry in its own context:
     the ~4 Hz position ticks re-render only the seek bar and the subtitle
     layer, never the rest of the chrome. ---- */
  const positionValue = useMemo(
    () => ({
      position,
      buffered,
      duration,
      sessionStart,
      // The seek bar is inert while a remux grows — the file isn't seekable
      // until the background job finishes (WI-5 v2).
      seekingDisabled: mode === "remux" && !remuxFinalized,
    }),
    [position, buffered, duration, sessionStart, mode, remuxFinalized],
  );

  /* ---- The party slice the chrome consumes, read into discrete locals so
     the memo below depends on stable per-field values (a room event changes
     them; a position tick never does — the controller object itself is a
     per-render identity and must not be a dependency). ---- */
  const partyState = party.state;
  const partySeats = party.seats;
  const partyPausedBy = party.pausedBy;
  const partyPlaying = party.transport?.playing ?? false;
  const partyFailureMessage = party.failureMessage;
  const partyItemTitle = party.itemTitle;
  const partyControlPending = party.controlPending;

  const value = useMemo<PlayerContextValue>(
    () => ({
      item: item ?? null,
      season: season ?? null,
      subtitleTracks: subtitleTracks ?? [],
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
            itemTitle: partyItemTitle,
            controlPending: partyControlPending,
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
        closeMini: requestCloseMini,
        enterMini,
        exitMini,
        openParty: (itemId: string, id: string) => {
          // The party belongs to `itemId` — the render-phase reset clears
          // party mode when the active item moves on, but not in the same
          // commit (item + party are set together by the player page).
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
      nextUpDurationMinutes, markers,
      hlsError, shouldOfferResume, resumePosition, qualityLevels, activeQuality,
      qualityControllable,
      playing, volume, muted, isFullscreen,
      buffering, preparingStream, offline, idle, videoError, settingsOpen,
      settingsTab, chatOpen, nextUpVisible, resumeOpen, autoplayNext, playerPrefs.nextUpWait, subtitle,
      subtitleOffset, subtitleStyle, loading, isHlsReady, isMini, playback, chapters, showChrome, poke,
      togglePlayAction, seekAction, seekExactAction, seekByAction, replayAction, forwardAction,
      setVolume, changeVolume,
      toggleMute, toggleFullscreen, enterMini, openSettings, openSubtitles,
      closeSettings, openChat, closeChat, setSubtitle, setSubtitleOffset, setSubtitleStyle, setQuality, setSettingsOpen,
      setSettingsTab, setNextUpVisible, setAutoplayNext, setResumeOpen,
      resumeFromPosition, refetchHls, dismissError, open, leave, requestCloseMini, exitMini,
      openPartyLeaveConfirm,
      leaveParty,
      // Party slice fields (stable across position ticks): discrete values,
      // NOT the controller object — its identity is per-render and would
      // recompute the context value at every room event.
      partyId,
      partyActive, partyState, partySeats, partyPausedBy, partyPlaying,
      partyFailureMessage, partyItemTitle, partyControlPending,
    ],
  );

  /* ---- The effective subtitle track: the selection, or a forced track
     while subtitles are off (forced tracks display regardless). ---- */
  const effectiveSubtitleId =
    subtitle ??
    subtitleTracks?.find((track) => track.forced && track.servable)?.id ??
    null;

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
            role="presentation"
            data-testid="player-stage"
            className={cn(
              "fixed bg-black transition-right duration-300",
              isMini
                ? "bottom-4 right-4 z-50 aspect-video w-mini-player max-w-mini-player overflow-hidden rounded-xl border border-outline-variant shadow-2xl"
                : settingsOpen || chatOpen
                  ? "inset-y-0 left-0 right-80 z-40"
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
              className="h-full w-full object-contain"
              playsInline
              onClick={togglePlayAction}
              onDoubleClick={toggleFullscreen}
            />
            <SubtitleLayer itemId={activeItemId} trackId={effectiveSubtitleId} offset={subtitleOffset} />
            {isMini ? <MiniPlayer /> : <PlayerShell />}
          </div>
        )}
        {/* Confirm-before-leave — shared by the chrome exits and the
            mini-player close. Rendered at the provider level so it floats over
            both the full player and the mini card. */}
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
