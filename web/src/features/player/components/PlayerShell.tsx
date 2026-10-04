import { memo, useCallback, useEffect, useMemo } from "react";
import { useNavigate } from "@tanstack/react-router";
import { NextUpCard } from "@/features/player/components/NextUpCard";
import { PartyChatPanel } from "@/features/player/components/party/PartyChatPanel";
import { PartyChatToast } from "@/features/player/components/party/PartyChatToast";
import { PartyPauseCard } from "@/features/player/components/party/PartyPauseCard";
import { PartyReactionsLayer } from "@/features/player/components/party/PartyReactionsLayer";
import { PlayerErrorOverlay } from "@/features/player/components/PlayerErrorOverlay";
import { PlayerControls } from "@/features/player/components/PlayerControls";
import { PlayerPlayButton } from "@/features/player/components/PlayerPlayButton";
import { PlayerTopBar } from "@/features/player/components/PlayerTopBar";
import { ResumeDialog } from "@/features/player/components/ResumeDialog";
import { SettingsPanel } from "@/features/player/components/SettingsPanel";
import { SkipMarkerPill } from "@/features/player/components/SkipMarkerPill";
import { usePlayer } from "@/features/player/hooks/use-player";
import { useItemExit } from "@/features/party/hooks/use-item-exit";
import { itemDisplayTitle } from "@/lib/item-title";
import { avatarUrl } from "@/features/profile/lib/avatar-art";
import { isServableSubtitleFormat } from "@/features/player/lib/player-utils";
import { displayLanguage } from "@/lib/format";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { AudioTrackOption } from "@/features/player/lib/settings-options";
import { useCurrentUser } from "@/hooks/use-auth";

/** The HLS ladder muxes one shared audio stream — no alternate tracks today.
 *  Module-level so the memoized SettingsPanel doesn't see a fresh array
 *  identity every render (a literal would defeat the memo). */
const NO_AUDIO_TRACKS: AudioTrackOption[] = [];

/**
 * Full-bleed player chrome (07): the top bar, transport, seek bar, overlays,
 * dialogs, and settings drawer that sit on top of the provider-owned video
 * stage. Rendered by `PlayerProvider` (not the player route) so it lives
 * inside the fullscreen stage together with the video.
 *
 * The root is pointer-transparent: clicks on the empty picture area must
 * reach the `<video>` (toggle play/pause); each interactive piece opts back
 * in with `pointer-events-auto`.
 *
 * Memoized: the provider re-renders on every position tick, and this chrome
 * reads no per-tick values (the seek bar subscribes itself via
 * `usePlayerPosition`) — so the whole shell bails out of the 4 Hz path.
 */
export const PlayerShell = memo(function PlayerShell() {
  const navigate = useNavigate();
  const { data: me } = useCurrentUser();
  const {
    item,
    season,
    hlsError,
    subtitleTracks,
    trickplay,
    nextUp,
    nextUpSeason,
    nextUpDurationMinutes,
    shouldOfferResume,
    resumePosition,
    qualityLevels,
    activeQuality,
    qualityControllable,
    state,
    derived,
    actions,
    party,
  } = usePlayer();

  const {
    togglePlay,
    seek,
    replay,
    forward,
    setVolume,
    toggleMute,
    toggleFullscreen,
    togglePip,
    openSettings,
    openSubtitles,
    closeSettings,
    openChat,
    closeChat,
    setSubtitle,
    setSubtitleOffset,
    setSubtitleStyle,
    setQuality,
    setNextUpVisible,
    setAutoplayNext,
    resumeFromPosition,
    dismissError,
    requestPartyLeave,
  } = actions;

  // Episode labels need the season number, which the item response never
  // carries — the season query is already cached from the detail page. The
  // season endpoint returns `{ season, show }`, so the number AND the show
  // title sit one level down. The top bar leads with the SHOW for episodes
  // (`13 Reasons Why (S1E1): Tape 1, Side A`) — never a bare episode title,
  // which left the player without any show or season context.
  const episodeLabel =
    item?.season_id != null && item.episode_number != null && season
      ? strings.detail.episodeNumber(season.season.season_number, item.episode_number)
      : "";
  const itemDisplayName = item ? (itemDisplayTitle(item) ?? "") : "";
  // Party mode: the server-composed label (`party.item_title` — the service's
  // `party_item_label`) is the single title source — it carries show + season
  // context even when this season query misses, and it never fabricates an
  // "Episode N" for unnamed episodes (itemDisplayTitle's fallback), so the
  // top bar cannot read differently from the lobby/nav it sits beside.
  const partyTitle = party?.itemTitle ?? null;
  const topBarTitle =
    partyTitle ??
    (item?.season_id != null && item.episode_number != null && season
      ? season.show.title
      : itemDisplayName);
  const topBarEpisodeLabel = partyTitle ? "" : episodeLabel;
  const topBarEpisodeName = partyTitle ? "" : episodeLabel ? itemDisplayName : "";
  const nextUpEpisodeLabel =
    nextUp?.season_id != null && nextUp.episode_number != null && nextUpSeason
      ? strings.detail.episodeNumber(nextUpSeason.season.season_number, nextUp.episode_number)
      : "";
  const nextUpDisplayName = nextUp ? (itemDisplayTitle(nextUp) ?? "") : "";

  const exitToItem = useItemExit();
  const onBack = useCallback(() => {
    // Episodes belong to a season page, not an item page — the browse flow's
    // canonical parent.
    if (item?.season_id) {
      void navigate({ to: "/season/$id", params: { id: item.season_id } });
    } else {
      exitToItem(item?.id);
    }
  }, [navigate, item, exitToItem]);
  const onClose = useCallback(() => void navigate({ to: "/" }), [navigate]);
  const onPartyExit = useCallback(() => exitToItem(item?.id), [exitToItem, item?.id]);

  // In party mode Back/Close confirm the leave first; a terminal room has
  // nothing to leave and navigates plainly.
  const handleBack = useCallback(() => {
    if (party?.active && !party.failureMessage) {
      requestPartyLeave(onPartyExit);
      return;
    }
    onBack();
  }, [party?.active, party?.failureMessage, requestPartyLeave, onPartyExit, onBack]);
  const handleClose = useCallback(() => {
    if (party?.active && !party.failureMessage) {
      requestPartyLeave(onPartyExit);
      return;
    }
    onClose();
  }, [party?.active, party?.failureMessage, requestPartyLeave, onPartyExit, onClose]);

  const handlePlayNext = useCallback(() => {
    if (nextUp?.id) void navigate({ to: "/player/$id", params: { id: nextUp.id } });
  }, [navigate, nextUp]);
  const handleCloseNextUp = useCallback(() => setNextUpVisible(false), [setNextUpVisible]);

  /* Autoplay with a zero wait means "no card at all": the next episode starts
     the instant the current one ends. Any non-zero wait keeps the card, which
     counts down the chosen number of seconds. */
  const nextUpWait = state.nextUpWait;
  const advanceImmediately = state.autoplayNext && nextUpWait === 0;
  useEffect(() => {
    if (!advanceImmediately || !state.nextUpVisible || !nextUp?.id) return;
    handlePlayNext();
  }, [advanceImmediately, state.nextUpVisible, nextUp?.id, handlePlayNext]);

  /* The resume dialog appears before any playback starts; dismissing it
     without choosing starts from the beginning (design 07 P7.2). */
  const handleResumeOpenChange = useCallback(
    (open: boolean) => {
      if (!open) resumeFromPosition(0);
    },
    [resumeFromPosition],
  );
  const handleResume = useCallback(() => {
    if (resumePosition != null) resumeFromPosition(resumePosition);
  }, [resumePosition, resumeFromPosition]);
  const handleRestart = useCallback(() => resumeFromPosition(0), [resumeFromPosition]);

  // PiP = the whole player minimizes into a floating card while the rest of
  // Mariner stays browsable. The provider navigates away from the player
  // page; leaving keeps the session alive (mini mode).
  const handleTogglePip = useCallback(() => {
    togglePip();
  }, [togglePip]);

  const pausedBy = party?.pausedBy;
  const chatOpen = state.chatOpen;
  const myUserId = me?.id ?? "";
  // A paused room is ROOM state, not this member's media state: while a
  // participant paused, the pause card must show even when THIS member is
  // still attaching to the shared window (a far-seek re-mint / live join
  // buffers before its first frame). Gating it behind the local player's
  // ready state made one member see "X paused" while the other — mid
  // re-anchor after a near-end seek — stared at a loading spinner instead.
  const partyPaused = party?.active === true && party.live && pausedBy != null;

  const overlay = (() => {
    // Party terminal states own the overlay: a dead room must not offer the
    // solo retry (which would silently remint a solo session), and an evicted
    // viewer gets rejoin copy instead of an infinite spinner.
    if (party?.failureMessage) {
      return (
        <PlayerErrorOverlay variant="failure" message={party.failureMessage}>
          <RetryButton label={strings.party.backToItem} onRetry={onPartyExit} />
        </PlayerErrorOverlay>
      );
    }
    if (state.offline) return <PlayerErrorOverlay variant="offline" />;
    if (hlsError) {
      return (
        <PlayerErrorOverlay variant="failure" message={strings.player.hlsSessionFailed}>
          <RetryButton onRetry={dismissError} />
        </PlayerErrorOverlay>
      );
    }
    if (state.videoError) {
      return (
        <PlayerErrorOverlay variant="failure" message={state.videoError}>
          <RetryButton onRetry={dismissError} />
        </PlayerErrorOverlay>
      );
    }
    if (state.loading || (state.buffering && !state.resumeOpen)) {
      // A paused room replaces the spinner with the pause card below — the
      // room cannot progress until someone resumes, so the card (with its
      // Resume CTA) is the honest foreground for a member still loading.
      if (partyPaused) return null;
      // The resume dialog is the foreground state — no playback has started
      // (buffering is still the initial value), so a spinner behind the prompt
      // would just be noise.
      return (
        <PlayerErrorOverlay
          variant="buffering"
          message={state.preparingStream ? strings.player.startingStream : undefined}
        />
      );
    }
    return null;
  })();

  // Stable array identity so the memoized SettingsPanel can bail out of the
  // 4 Hz position-tick re-renders (the mapping is derived from subtitleTracks).
  //
  // Every track is listed — unservable bitmap tracks become disabled rows
  // rather than silently vanishing (the resolver still auto-selects servable
  // formats only). Until `servable`/`hearing_impaired` land in the generated
  // schema they are read defensively, falling back to the format predicate.
  const subtitleOptions = useMemo(
    () =>
      subtitleTracks.map((track) => {
        const languageName = displayLanguage(track.language) ?? "";
        const servable =
          "servable" in track && typeof track.servable === "boolean"
            ? track.servable
            : isServableSubtitleFormat(track.format);
        const hearingImpaired =
          "hearing_impaired" in track && typeof track.hearing_impaired === "boolean"
            ? track.hearing_impaired
            : false;
        return {
          id: track.id,
          label: languageName || track.language || strings.player.default,
          languageName,
          language: track.language ?? "",
          forced: track.forced,
          servable,
          hearingImpaired,
        };
      }),
    [subtitleTracks],
  );

  // Center-slot visibility — shared by the plain play button and the party
  // pause card (same exclusions; exactly one of them may render).
  const centerIdle =
    !state.playing &&
    !state.nextUpVisible &&
    !state.videoError &&
    !state.loading &&
    !state.buffering &&
    !state.resumeOpen;
  const pausedByMe =
    party?.pausedBy != null && me != null && party.pausedBy.user_id === me.id;

  return (
    <div className="pointer-events-none absolute inset-0 overflow-hidden">
      {/* Chrome scrim. Gated on `showChrome` like every other chrome piece —
          always-on it dims the top/bottom of every frame for the whole session. */}
      <div
        data-testid="player-scrim"
        className={cn(
          "pointer-events-none absolute inset-0 bg-linear-to-b from-black/60 via-transparent to-black/70 transition-opacity duration-300",
          derived.showChrome ? "opacity-100" : "opacity-0",
        )}
      />

      {overlay}

      {/* Top bar */}
      <PlayerTopBar
        title={topBarTitle}
        episodeLabel={topBarEpisodeLabel}
        episodeName={topBarEpisodeName}
        chromeVisible={derived.showChrome}
        onBack={handleBack}
        onClose={handleClose}
        party={
          party?.active && party.live ? { seats: party.seats, playing: party.playing } : undefined
        }
        chat={
          party?.active && party.live
            ? { partyId: party.id, open: chatOpen, onOpen: openChat }
            : undefined
        }
      />

      {/* Central play/pause — while a participant paused the room the party
          pause card REPLACES the plain play button (one control, not a button
          plus a separate bottom pill); solo playback keeps the plain button.
          The card also shows while this member is still loading/buffering the
          window (see `partyPaused` above) — solo's centerIdle gate would hide
          it behind the spinner otherwise. */}
      {partyPaused &&
      !state.nextUpVisible &&
      !state.videoError &&
      !state.resumeOpen &&
      !state.offline &&
      !hlsError ? (
        <PartyPauseCard
          actorName={pausedBy.display_name}
          actorAvatar={avatarUrl(pausedBy.avatar_key)}
          pausedByMe={pausedByMe}
          isEpisode={item?.season_id != null && item.episode_number != null}
          chromeVisible={derived.showChrome}
          controlPending={party.controlPending}
          onResume={togglePlay}
        />
      ) : centerIdle ? (
        <PlayerPlayButton
          visible={!state.playing}
          chromeVisible={derived.showChrome}
          onPlay={togglePlay}
        />
      ) : null}

      {/* Bottom controls — inert when hidden, mirroring the top bar, so the
          invisible seek bar and transport buttons leave the tab order. */}
      <div
        inert={!derived.showChrome}
        className={cn(
          "absolute bottom-0 left-0 z-20 w-full p-gutter-desktop transition-opacity duration-300",
          derived.showChrome ? "pointer-events-auto opacity-100" : "pointer-events-none opacity-0",
        )}
      >
        <PlayerControls
          playing={state.playing}
          trickplay={trickplay}
          volume={state.volume}
          muted={state.muted}
          isFullscreen={state.isFullscreen}
          onTogglePlay={togglePlay}
          onSeek={seek}
          onVolumeChange={setVolume}
          onToggleMute={toggleMute}
          onOpenSettings={openSettings}
          onOpenSubtitles={openSubtitles}
          onTogglePip={handleTogglePip}
          onToggleFullscreen={toggleFullscreen}
          onReplay={replay}
          onForward={forward}
        />
      </div>

      {/* Skip intro/credits pill (P7.7) — keyed by item so a new episode
          starts with fresh one-shot suppression state. Independent of the
          chrome idle timer: it is its own attention-grab with its own
          countdown. */}
      <SkipMarkerPill key={item?.id ?? "none"} />

      {/* Overlays */}
      {shouldOfferResume && resumePosition != null && (
        <ResumeDialog
          open={state.resumeOpen}
          onOpenChange={handleResumeOpenChange}
          resumeAt={resumePosition}
          onResume={handleResume}
          onRestart={handleRestart}
        />
      )}
      {/* Up next — never in party mode: a party is single-item, and
          a member must not be offered a solo advance to the next episode (the
          shared room has no queue). The fetch is disabled in party mode too;
          this gate also covers a stale solo cache for the same item. */}
      {!party?.active && state.nextUpVisible && nextUp && !advanceImmediately && (
        <NextUpCard
          title={nextUpSeason ? nextUpSeason.show.title : nextUpDisplayName}
          episodeLabel={nextUpEpisodeLabel}
          episodeName={nextUpSeason ? nextUpDisplayName : undefined}
          durationMinutes={nextUpDurationMinutes}
          backdropUrl={nextUp.poster_url ?? null}
          autoplay={state.autoplayNext}
          countdownSeconds={nextUpWait}
          onAutoplayChange={setAutoplayNext}
          onPlay={handlePlayNext}
          onClose={handleCloseNextUp}
          onBackToBrowse={onClose}
          onCountdownEnd={handlePlayNext}
        />
      )}
      <SettingsPanel
        open={state.settingsOpen}
        onClose={closeSettings}
        initialTab={state.settingsTab}
        qualities={qualityLevels}
        activeQuality={activeQuality}
        onQualityChange={setQuality}
        qualityControllable={qualityControllable}
        mode={state.mode}
        audioTracks={NO_AUDIO_TRACKS}
        activeAudio={null}
        onAudioChange={() => {}}
        subtitleTracks={subtitleOptions}
        activeSubtitle={state.subtitle}
        onSubtitleChange={setSubtitle}
        subtitleOffset={state.subtitleOffset}
        onSubtitleOffsetChange={setSubtitleOffset}
        subtitleStyle={state.subtitleStyle}
        onSubtitleStyleChange={setSubtitleStyle}
      />
      {/* Party chat (drawer) + fly reactions — player surface, live rooms
          only. Throw-away: chat dies with the room; it lives on its own chat
          cache (written by usePartyRoom) and never touches the detail row. */}
      {party?.active && party.live && party.id && (
        <PartyChatPanel
          partyId={party.id}
          myUserId={myUserId}
          open={chatOpen}
          onClose={closeChat}
        />
      )}
      {party?.active && party.live && party.id && <PartyReactionsLayer partyId={party.id} />}
      {party?.active && party.live && party.id && (
        <PartyChatToast partyId={party.id} open={chatOpen} onOpen={openChat} />
      )}
    </div>
  );
});

/** Small shared action affordance for the failure overlays. */
function RetryButton({ onRetry, label = strings.player.retry }: { onRetry: () => void; label?: string }) {
  return (
    <button
      type="button"
      onClick={onRetry}
      className="pointer-events-auto mt-4 rounded-lg bg-accent-sea-glass px-4 py-2 text-sm font-medium text-on-primary transition-colors hover:opacity-90"
    >
      {label}
    </button>
  );
}
