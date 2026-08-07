import { useCallback } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { CastDialog } from "@/pages/player/cast-dialog";
import { ChaptersPanel } from "@/pages/player/chapters-panel";
import { PlayerErrorOverlay } from "@/pages/player/error-overlay";
import { NextUpCard } from "@/pages/player/next-up-card";
import { PlayerControls } from "@/pages/player/player-controls";
import { PlayerPlayButton } from "@/pages/player/player-play-button";
import { PlayerTopBar } from "@/pages/player/player-top-bar";
import { PreviouslyOn } from "@/pages/player/previously-on";
import { ResumeDialog } from "@/pages/player/resume-dialog";
import { SettingsPanel } from "@/pages/player/settings-panel";
import { SkipIntroPill } from "@/pages/player/skip-intro-pill";
import { BROWSER_DEVICE_ID, ART_BASE_URL } from "@/lib/constants";
import { NEXT_UP_COUNTDOWN, usePlayer, type PlayerCastDevice, type PlayerChapter } from "@/hooks/use-player";
import { ArtImage } from "@/components/ui/art-image";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/**
 * Full-bleed player (07). Playback state lives in usePlayer(); the page
 * composes the route-scoped chrome components. Media is dummy (backdrop +
 * simulated clock) — no stream integration yet.
 *
 * Every callback handed to the chrome children is stable (useCallback) so the
 * memoized leaves only re-render when their actual values change — the 1 Hz
 * position tick never re-renders a closed dialog.
 */
export function PlayerPage() {
  const { id } = useParams({ from: "/auth-guard/player/$id" });
  const navigate = useNavigate();
  const { ctx, containerRef, nextUpData, state, derived, actions } = usePlayer();
  // The members of `actions` are referentially stable (useCallback/useState
  // setters) — destructure them so the wrappers below depend on the stable
  // functions, not the (fresh each render) actions object.
  const { setVolume, setMuted, setCastDeviceId, onSeek, closeChapters, startPlayback, setShowRecap, setNextUpVisible } =
    actions;

  const onBack = useCallback(() => void navigate({ to: "/item/$id", params: { id } }), [navigate, id]);
  const onClose = useCallback(() => void navigate({ to: "/" }), [navigate]);

  const handleVolumeChange = useCallback(
    (value: number) => {
      setVolume(value);
      setMuted(false);
    },
    [setVolume, setMuted],
  );
  const handleToggleMute = useCallback(() => setMuted((value) => !value), [setMuted]);
  // PiP needs a real <video> element — the control stays visible but disabled
  // until the streaming swap wires it.
  const handleCastSelect = useCallback(
    (device: PlayerCastDevice) => setCastDeviceId(device.id),
    [setCastDeviceId],
  );
  const handleSelectBrowser = useCallback(() => setCastDeviceId(BROWSER_DEVICE_ID), [setCastDeviceId]);
  const handleChapterSelect = useCallback(
    (chapter: PlayerChapter) => {
      onSeek(chapter.time);
      closeChapters();
    },
    [onSeek, closeChapters],
  );
  const handleResume = useCallback(() => startPlayback(ctx.resumeAt), [startPlayback, ctx.resumeAt]);
  const handleRestart = useCallback(() => startPlayback(0), [startPlayback]);
  const handleSkipIntro = useCallback(() => onSeek(ctx.introEndSeconds), [onSeek, ctx.introEndSeconds]);
  const handlePlayFromStart = useCallback(() => startPlayback(0), [startPlayback]);
  const handleRecapSkip = useCallback(() => setShowRecap(false), [setShowRecap]);
  const handleNextUpClose = useCallback(() => setNextUpVisible(false), [setNextUpVisible]);

  return (
    <div
      ref={containerRef}
      className="group relative h-screen w-screen overflow-hidden bg-black text-on-surface"
      onMouseMove={actions.poke}
      onMouseDown={actions.poke}
      onKeyDown={actions.poke}
    >
      {/* Video layer (simulated with artwork + scrim) */}
      <ArtImage
        src={`${ART_BASE_URL}/${ctx.backdropSeed}-player/1920/1080`}
        alt=""
        loading="eager"
        className="absolute inset-0 h-full w-full object-cover opacity-80"
      />
      <div className="pointer-events-none absolute inset-0 bg-gradient-to-b from-primary-container/80 via-transparent to-primary-container/90" />

      {state.offline ? (
        <PlayerErrorOverlay variant="offline" />
      ) : (
        state.buffering && <PlayerErrorOverlay variant="buffering" />
      )}

      {/* Top bar */}
      <PlayerTopBar
        title={ctx.title}
        episodeLabel={ctx.episodeLabel}
        castDeviceName={derived.castDevice?.name ?? strings.player.thisBrowser}
        chromeVisible={derived.showChrome}
        onBack={onBack}
        onClose={onClose}
        onOpenCast={actions.openCast}
        onOpenChapters={actions.openChapters}
      />

      {/* Central play/pause */}
      <PlayerPlayButton
        visible={!state.playing && !state.nextUpVisible && !state.showRecap}
        chromeVisible={derived.showChrome}
        onPlay={actions.togglePlay}
      />

      {/* Skip intro pill */}
      <SkipIntroPill visible={state.showSkipIntro && derived.showChrome} onSkip={handleSkipIntro} />

      {/* Bottom controls — inert when hidden, mirroring the top bar, so the
          invisible seek bar and transport buttons leave the tab order. */}
      <div
        inert={!derived.showChrome}
        className={cn("absolute bottom-0 left-0 z-20 w-full p-gutter-desktop transition-opacity duration-300", derived.showChrome ? "opacity-100" : "pointer-events-none opacity-0")}
      >
        <PlayerControls
          playing={state.playing}
          position={state.position}
          duration={ctx.duration}
          buffered={state.buffered}
          previewSeed={ctx.backdropSeed}
          volume={state.volume}
          muted={state.muted}
          isFullscreen={state.isFullscreen}
          onTogglePlay={actions.togglePlay}
          onSeek={actions.onSeek}
          onVolumeChange={handleVolumeChange}
          onToggleMute={handleToggleMute}
          onOpenSettings={actions.openSettings}
          onOpenSubtitles={actions.openSubtitles}
          onToggleFullscreen={actions.toggleFullscreen}
          onReplay={actions.onReplay}
          onForward={actions.onForward}
        />
      </div>

      {/* Overlays */}
      <ResumeDialog
        open={state.resumeOpen}
        onOpenChange={actions.setResumeOpen}
        resumeAt={ctx.resumeAt}
        onResume={handleResume}
        onRestart={handleRestart}
      />
      {state.showRecap && (
        <PreviouslyOn
          title={strings.player.episodeTitle(ctx.title, ctx.episodeLabel)}
          bullets={ctx.recapBullets}
          onPlay={handlePlayFromStart}
          onSkip={handleRecapSkip}
        />
      )}
      {state.nextUpVisible && (
        <NextUpCard
          {...nextUpData}
          backdropUrl={`${ART_BASE_URL}/${nextUpData.backdropSeed}-next/640/360`}
          autoplay={state.autoplayNext}
          countdownSeconds={NEXT_UP_COUNTDOWN}
          onAutoplayChange={actions.setAutoplayNext}
          onPlay={handlePlayFromStart}
          onClose={handleNextUpClose}
          onCountdownEnd={handlePlayFromStart}
        />
      )}
      <CastDialog
        open={state.castOpen}
        onOpenChange={actions.setCastOpen}
        devices={ctx.devices}
        activeDeviceId={state.castDeviceId}
        onSelect={handleCastSelect}
        onSelectBrowser={handleSelectBrowser}
      />
      <SettingsPanel
        open={state.settingsOpen}
        onClose={actions.closeSettings}
        initialTab={state.settingsTab}
        qualities={ctx.qualities}
        activeQuality={state.quality}
        onQualityChange={actions.setQuality}
        audioTracks={ctx.audioTracks}
        activeAudio={state.audio}
        onAudioChange={actions.setAudio}
        subtitleTracks={ctx.subtitleTracks}
        activeSubtitle={state.subtitle}
        onSubtitleChange={actions.setSubtitle}
      />
      <ChaptersPanel
        open={state.chaptersOpen}
        onClose={actions.closeChapters}
        chapters={ctx.chapters}
        previewSeed={ctx.backdropSeed}
        activeChapterId={derived.activeChapter.id}
        onSelect={handleChapterSelect}
      />
    </div>
  );
}
