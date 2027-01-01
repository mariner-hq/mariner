import { memo, useCallback, useEffect, useMemo, useRef } from "react";
import { EpisodeDrawer } from "@/features/player/components/EpisodeDrawer";
import { useEpisodeNavigation } from "@/features/player/hooks/use-episode-navigation";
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
import { displayLanguage } from "@/lib/format";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { useCurrentUser } from "@/hooks/use-auth";


/**
 * Full-bleed player chrome over the provider-owned video stage. The root is
 * pointer-transparent so clicks reach the `<video>` (each control opts back in),
 * and the shell is memoized to bail out of the provider's 4 Hz position ticks.
 */
export const PlayerShell = memo(function PlayerShell() {
  const navigate = useNavigate();
  const { data: me } = useCurrentUser();
  const {
    item,
    season,
    hlsError,
    subtitleTracks,
    activeAudio,
    audioTracks,
    trickplay,
    chapters,
    nextUp,
    nextUpSeason,
    nextUpDurationMinutes,
    shouldOfferResume,
    resumePosition,
    qualityLevels,
    activeQuality,
    qualityControllable,
    hdrToggleAvailable,
    hdrEnabled,
    hdrTransitioning,
    hdrKind,
    state,
    derived,
    actions,
    party,
  } = usePlayer();

  const {
    togglePlay,
    seek,
    seekExact,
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
    setAudio,
    clearPartyBurn,
    setSubtitleOffset,
    setSubtitleStyle,
    setQuality,
    setHdrEnabled,
    setNextUpVisible,
    setAutoplayNext,
    resumeFromPosition,
    dismissError,
    requestPartyLeave,
  } = actions;

  // Episode labels need the season number, which the item response never
  // carries; the cached season query returns `{ season, show }`.
  const episodeLabel =
    item?.season_id != null && item.episode_number != null && season
      ? strings.detail.episodeNumber(season.season.season_number, item.episode_number)
      : "";
  const itemDisplayName = item ? (itemDisplayTitle(item) ?? "") : "";
  // In party mode the server-composed label is the single title source: it
  // carries show/season context even when this season query misses.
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
    // Episodes belong to a season page, not an item page.
    if (item?.season_id) {
      void navigate({ to: "/season/$id", params: { id: item.season_id } });
    } else {
      exitToItem(item?.id);
    }
  }, [navigate, item, exitToItem]);
  const onClose = useCallback(() => void navigate({ to: "/" }), [navigate]);
  const onPartyExit = useCallback(() => exitToItem(item?.id), [exitToItem, item?.id]);

  // In party mode Back/Close confirm the leave first; a dead room navigates plainly.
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

  const { controls: episodeControls, drawer, playNext: handlePlayNext } = useEpisodeNavigation();
  const handleChapterSelect = useCallback(
    (seconds: number) => seekExact(seconds),
    [seekExact],
  );
  const episodesTrigger = useRef<HTMLButtonElement>(null);
  const restoreTransport = useRef(false);
  const handleCloseNextUp = useCallback(() => {
    restoreTransport.current = true;
    setNextUpVisible(false);
  }, [setNextUpVisible]);

  /* Autoplay with a zero wait means no card at all — the next episode starts
     the instant this one ends; any non-zero wait keeps the countdown card. */
  const nextUpWait = state.nextUpWait;
  const advanceImmediately = state.autoplayNext && nextUpWait === 0;
  const showNextUp = !party?.active && state.nextUpVisible && !!nextUp && !advanceImmediately;
  const showChrome = !showNextUp && derived.showChrome;
  useEffect(() => {
    if (showNextUp || !restoreTransport.current) return;
    restoreTransport.current = false;
    // A closing drawer cannot restore focus to a trigger while its bar is inert.
    if (document.activeElement === document.body) {
      episodesTrigger.current?.focus();
    }
  }, [showNextUp]);
  useEffect(() => {
    if (!advanceImmediately || !state.nextUpVisible || !nextUp?.id) return;
    handlePlayNext();
  }, [advanceImmediately, state.nextUpVisible, nextUp?.id, handlePlayNext]);

  /* Dismissing the resume dialog without choosing starts from the beginning. */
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

  // PiP minimizes the whole player into a floating card while Mariner stays
  // browsable; leaving the player page keeps the session alive (mini mode).
  const handleTogglePip = useCallback(() => {
    togglePip();
  }, [togglePip]);

  const pausedBy = party?.pausedBy;
  const chatOpen = state.chatOpen;
  const myUserId = me?.id ?? "";
  // A paused room is ROOM state, not this member's media state: the card must
  // show even while this member is still buffering the shared window, so it is
  // not gated behind the local player's ready state.
  const partyPaused = party?.active === true && party.live && pausedBy != null;

  const overlay = (() => {
    // Party terminal states own the overlay: a dead room must not offer the
    // solo retry, and an evicted viewer gets rejoin copy, not a spinner.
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
      // room cannot progress until someone resumes.
      if (partyPaused) return null;
      // No playback has started while the resume dialog is up, so a spinner
      // behind the prompt would just be noise.
      return (
        <PlayerErrorOverlay variant="buffering" />
      );
    }
    return null;
  })();

  // Stable array identity so the memoized SettingsPanel can bail out of the
  // 4 Hz ticks. Bitmap tracks are listed with an honest note; they are
  // selectable only while HLS transcoding can burn them into the video.
  const canBurnIn = state.playback?.mode === "hls";
  const subtitleOptions = useMemo(
    () =>
      subtitleTracks.map((track) => {
        const languageName = displayLanguage(track.language) ?? "";
        return {
          id: track.id,
          label: languageName || track.language || strings.player.default,
          languageName,
          language: track.language ?? "",
          detail: track.title ?? null,
          forced: track.forced,
          servable: track.servable,
          burnable: track.burnable,
          selectable: track.servable || (track.burnable && canBurnIn),
          hearingImpaired: track.hearing_impaired,
        };
      }),
    [subtitleTracks, canBurnIn],
  );

  const qualitySettings = useMemo(() => ({
    qualities: qualityLevels,
    activeQuality,
    onQualityChange: setQuality,
    controllable: qualityControllable,
    hdrAvailable: hdrToggleAvailable,
    hdrEnabled,
    hdrTransitioning,
    hdrKind,
    onHdrChange: setHdrEnabled,
    explanation: state.playback,
  }), [qualityLevels, activeQuality, setQuality, qualityControllable, hdrToggleAvailable, hdrEnabled, hdrTransitioning, hdrKind, setHdrEnabled, state.playback]);
  const audioSettings = useMemo(() => ({
    audioTracks,
    activeAudio,
    onAudioChange: setAudio,
  }), [audioTracks, activeAudio, setAudio]);
  const subtitlesSettings = useMemo(() => ({
    subtitleTracks: subtitleOptions,
    activeSubtitle: state.subtitle,
    onSubtitleChange: setSubtitle,
    subtitleOffset: state.subtitleOffset,
    onSubtitleOffsetChange: setSubtitleOffset,
    subtitleStyle: state.subtitleStyle,
    onSubtitleStyleChange: setSubtitleStyle,
    sharedBurnTrackId: party?.burnedSubtitleTrackId ?? null,
    onClearSharedBurn: party?.active && party.live ? clearPartyBurn : undefined,
  }), [subtitleOptions, state.subtitle, setSubtitle, state.subtitleOffset, setSubtitleOffset, state.subtitleStyle, setSubtitleStyle, party?.burnedSubtitleTrackId, party?.active, party?.live, clearPartyBurn]);
  const chaptersSettings = useMemo(() => ({
    chapters,
    onSelect: handleChapterSelect,
  }), [chapters, handleChapterSelect]);

  // Shared by the plain play button and the party pause card — exactly one renders.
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
      {/* Chrome scrim, gated on `showChrome` — always-on it dims every frame. */}
      <div
        data-testid="player-scrim"
        className={cn(
          "pointer-events-none absolute inset-0 bg-linear-to-b from-black/60 via-transparent to-black/70 transition-opacity duration-300",
          showChrome ? "opacity-100" : "opacity-0",
        )}
      />

      {overlay}

      {party?.retrySync && !party.failureMessage && (
        <div className="absolute inset-x-0 top-20 z-20 flex justify-center">
          <div role="status" className="pointer-events-auto rounded-lg bg-black/75 px-3 py-2 text-sm text-white">
            {strings.party.syncWarning}{" "}
            <button type="button" className="underline" onClick={party.retrySync}>
              {strings.party.retry}
            </button>
          </div>
        </div>
      )}

      <PlayerTopBar
        title={topBarTitle}
        episodeLabel={topBarEpisodeLabel}
        episodeName={topBarEpisodeName}
        chromeVisible={showChrome}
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

      {/* While a participant paused the room, the party pause card REPLACES the
          plain play button; it also shows while this member is still buffering. */}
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
          chromeVisible={showChrome}
          controlPending={party.controlPending}
          onResume={togglePlay}
        />
      ) : centerIdle ? (
        <PlayerPlayButton
          visible={!state.playing}
          chromeVisible={showChrome}
          onPlay={togglePlay}
        />
      ) : null}

      {/* Inert when hidden so the invisible seek bar and buttons leave the tab order. */}
      <div
        inert={!showChrome}
        className={cn(
          "absolute inset-x-0 bottom-0 z-20 w-full p-gutter-desktop transition-opacity duration-300",
          showChrome ? "pointer-events-auto opacity-100" : "pointer-events-none opacity-0",
        )}
      >
        <PlayerControls
          episodes={episodeControls}
          episodesTrigger={episodesTrigger}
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

      {/* Keyed by item so a new episode starts with fresh one-shot suppression;
          it has its own countdown and ignores the chrome idle timer. */}
      <SkipMarkerPill key={item?.id ?? "none"} />

      {drawer && <EpisodeDrawer {...drawer} />}

      {shouldOfferResume && resumePosition != null && (
        <ResumeDialog
          open={state.resumeOpen}
          onOpenChange={handleResumeOpenChange}
          resumeAt={resumePosition}
          onResume={handleResume}
          onRestart={handleRestart}
        />
      )}
      {/* Never in party mode: the room is single-item and has no queue, and the
          fetch is disabled there too — this also covers a stale solo cache. */}
      {showNextUp && (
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
        quality={qualitySettings}
        audio={audioSettings}
        subtitles={subtitlesSettings}
        chapters={chaptersSettings}
      />
      {/* Party chat drawer + fly reactions — live rooms only; chat dies with the room. */}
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
