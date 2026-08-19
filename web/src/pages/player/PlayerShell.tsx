import { useCallback } from "react";
import { useNavigate } from "@tanstack/react-router";
import { NextUpCard } from "@/pages/player/NextUpCard";
import { PlayerErrorOverlay } from "@/pages/player/PlayerErrorOverlay";
import { PlayerControls } from "@/pages/player/PlayerControls";
import { PlayerPlayButton } from "@/pages/player/PlayerPlayButton";
import { PlayerTopBar } from "@/pages/player/PlayerTopBar";
import { ResumeDialog } from "@/pages/player/ResumeDialog";
import { SettingsPanel } from "@/pages/player/SettingsPanel";
import { NEXT_UP_COUNTDOWN, usePlayer } from "@/hooks/use-player";
import { useTechnicalInfo } from "@/hooks/use-items";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/**
 * Full-bleed player chrome (07): the top bar, transport, seek bar, overlays,
 * dialogs, and settings drawer that sit on top of the provider-owned video
 * stage. Rendered by `PlayerProvider` (not the player route) so it lives
 * inside the fullscreen stage together with the video.
 *
 * The root is pointer-transparent: clicks on the empty picture area must
 * reach the `<video>` (toggle play/pause); each interactive piece opts back
 * in with `pointer-events-auto`.
 */
export function PlayerShell() {
  const navigate = useNavigate();
  const {
    item,
    season,
    hlsError,
    subtitleTracks,
    trickplay,
    nextUp,
    nextUpSeason,
    shouldOfferResume,
    resumePosition,
    qualityLevels,
    activeQuality,
    sessionStart,
    state,
    derived,
    actions,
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
    setSubtitle,
    setSubtitleOffset,
    setSubtitleStyle,
    setQuality,
    setNextUpVisible,
    setAutoplayNext,
    resumeFromPosition,
    dismissError,
  } = actions;

  // Episode labels need the season number, which the item response never
  // carries — the season query is already cached from the detail page. The
  // season endpoint returns `{ season, show }`, so the number sits one level
  // down.
  const episodeLabel =
    item?.season_id != null && item.episode_number != null && season
      ? strings.detail.episodeNumber(season.season.season_number, item.episode_number)
      : "";
  const nextUpEpisodeLabel =
    nextUp?.season_id != null && nextUp.episode_number != null && nextUpSeason
      ? strings.detail.episodeNumber(nextUpSeason.season.season_number, nextUp.episode_number)
      : "";

  // Runtime comes from the probe, not the metadata value (the app-wide rule).
  const { data: nextUpTechnical } = useTechnicalInfo(nextUp?.id ?? "");
  const nextUpDurationMinutes =
    nextUpTechnical?.summary?.duration_seconds != null
      ? Math.round(nextUpTechnical.summary.duration_seconds / 60)
      : undefined;

  const onBack = useCallback(() => void navigate({ to: "/item/$id", params: { id: item?.id ?? "" } }), [navigate, item]);
  const onClose = useCallback(() => void navigate({ to: "/" }), [navigate]);

  const handlePlayNext = useCallback(() => {
    if (nextUp?.id) void navigate({ to: "/player/$id", params: { id: nextUp.id } });
  }, [navigate, nextUp]);
  const handleCloseNextUp = useCallback(() => setNextUpVisible(false), [setNextUpVisible]);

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

  const overlay = (() => {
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

  const subtitleOptions = subtitleTracks.map((track) => ({
    id: track.id,
    label: track.language ? track.language : strings.player.default,
    language: track.language ?? "",
    forced: track.forced,
  }));

  return (
    <div className="pointer-events-none absolute inset-0 overflow-hidden">
      {/* Scrim for chrome readability */}
      <div className="pointer-events-none absolute inset-0 bg-gradient-to-b from-black/60 via-transparent to-black/70" />

      {overlay}

      {/* Top bar */}
      <PlayerTopBar
        title={item?.title ?? ""}
        episodeLabel={episodeLabel}
        chromeVisible={derived.showChrome}
        onBack={onBack}
        onClose={onClose}
      />

      {/* Central play/pause */}
      <PlayerPlayButton
        visible={!state.playing && !state.nextUpVisible && !state.videoError && !state.loading && !state.buffering && !state.resumeOpen}
        chromeVisible={derived.showChrome}
        onPlay={togglePlay}
      />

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
          position={state.position}
          duration={state.duration}
          buffered={state.buffered}
          sessionStart={sessionStart}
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
      {state.nextUpVisible && nextUp && (
        <NextUpCard
          title={nextUp.title ?? ""}
          episodeLabel={nextUpEpisodeLabel}
          episodeName=""
          durationMinutes={nextUpDurationMinutes}
          backdropUrl={nextUp.poster_url ?? null}
          autoplay={state.autoplayNext}
          countdownSeconds={NEXT_UP_COUNTDOWN}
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
        mode={state.mode}
        audioTracks={[]}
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
    </div>
  );
}

/** Small shared retry affordance for the failure overlays. */
function RetryButton({ onRetry }: { onRetry: () => void }) {
  return (
    <button
      type="button"
      onClick={onRetry}
      className="pointer-events-auto mt-4 rounded-lg bg-accent-sea-glass px-4 py-2 text-sm font-medium text-on-primary transition-colors hover:opacity-90"
    >
      {strings.player.retry}
    </button>
  );
}
