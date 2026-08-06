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
import { NEXT_UP_COUNTDOWN, usePlayer } from "@/hooks/use-player";
import { ART_BASE_URL } from "@/lib/constants";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/**
 * Full-bleed player (07). Playback state lives in usePlayer(); the page
 * composes the route-scoped chrome components. Media is dummy (backdrop +
 * simulated clock) — no stream integration yet.
 */
export function PlayerPage() {
  const { id } = useParams({ from: "/auth-guard/player/$id" });
  const navigate = useNavigate();
  const { ctx, containerRef, nextUpData, state, derived, actions } = usePlayer();

  return (
    <div
      ref={containerRef}
      className="group relative h-screen w-screen overflow-hidden bg-black text-on-surface"
      onMouseMove={actions.poke}
      onMouseDown={actions.poke}
      onKeyDown={actions.poke}
    >
      {/* Video layer (simulated with artwork + scrim) */}
      <img
        src={`https://picsum.photos/seed/${ctx.backdropSeed}-player/1920/1080`}
        alt=""
        className="absolute inset-0 h-full w-full object-cover opacity-80"
      />
      <div className="pointer-events-none absolute inset-0 bg-gradient-to-b from-primary-container/80 via-transparent to-primary-container/90" />

      {state.offline && <PlayerErrorOverlay variant="offline" />}
      {state.buffering && <PlayerErrorOverlay variant="buffering" />}

      {/* Top bar */}
      <PlayerTopBar
        title={ctx.title}
        episodeLabel={ctx.episodeLabel}
        castDeviceName={derived.castDevice?.name ?? strings.player.thisBrowser}
        chromeVisible={derived.showChrome}
        onBack={() => void navigate({ to: "/item/$id", params: { id } })}
        onClose={() => void navigate({ to: "/" })}
        onOpenCast={() => actions.setCastOpen(true)}
        onOpenChapters={() => actions.setChaptersOpen(true)}
      />

      {/* Central play/pause */}
      <PlayerPlayButton
        visible={!state.playing && !state.nextUpVisible && !state.showRecap}
        chromeVisible={derived.showChrome}
        onPlay={actions.togglePlay}
      />

      {/* Skip intro pill */}
      <SkipIntroPill visible={state.showSkipIntro && derived.showChrome} onSkip={() => actions.onSeek(ctx.introEndSeconds)} />

      {/* Bottom controls */}
      <div className={cn("absolute bottom-0 left-0 z-20 w-full p-gutter-desktop transition-opacity duration-300", derived.showChrome ? "opacity-100" : "pointer-events-none opacity-0")}>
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
          onVolumeChange={(value) => {
            actions.setVolume(value);
            actions.setMuted(false);
          }}
          onToggleMute={() => actions.setMuted((value) => !value)}
          onOpenSettings={() => actions.setSettingsOpen(true)}
          onOpenSubtitles={() => actions.setSettingsOpen(true)}
          onTogglePip={() => {
            // Real PiP needs a <video> element — wired when streaming lands.
          }}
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
        onResume={() => actions.startPlayback(ctx.resumeAt)}
        onRestart={() => actions.startPlayback(0)}
      />
      {state.showRecap && (
        <PreviouslyOn
          title={`${ctx.title} — ${ctx.episodeLabel}`}
          bullets={ctx.recapBullets}
          onPlay={() => actions.startPlayback(0)}
          onSkip={() => actions.setShowRecap(false)}
        />
      )}
      {state.nextUpVisible && (
        <NextUpCard
          {...nextUpData}
          backdropUrl={`${ART_BASE_URL}/${nextUpData.backdropSeed}-next/640/360`}
          autoplay={state.autoplayNext}
          countdownSeconds={NEXT_UP_COUNTDOWN}
          onAutoplayChange={actions.setAutoplayNext}
          onPlay={() => actions.startPlayback(0)}
          onClose={() => actions.setNextUpVisible(false)}
          onCountdownEnd={() => actions.startPlayback(0)}
        />
      )}
      <CastDialog
        open={state.castOpen}
        onOpenChange={actions.setCastOpen}
        devices={ctx.devices}
        activeDeviceId={state.castDeviceId}
        onSelect={(device) => actions.setCastDeviceId(device.id)}
      />
      <SettingsPanel
        open={state.settingsOpen}
        onClose={() => actions.setSettingsOpen(false)}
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
        onClose={() => actions.setChaptersOpen(false)}
        chapters={ctx.chapters}
        previewSeed={ctx.backdropSeed}
        activeChapterId={derived.activeChapter.id}
        onSelect={(chapter) => {
          actions.onSeek(chapter.time);
          actions.setChaptersOpen(false);
        }}
      />
    </div>
  );
}
