import { useCallback, useEffect, useMemo, useState } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { PlayerControls } from "@/features/player/components/PlayerControls";
import { PlayerErrorOverlay } from "@/features/player/components/PlayerErrorOverlay";
import { PlayerPlayButton } from "@/features/player/components/PlayerPlayButton";
import { PlayerTopBar } from "@/features/player/components/PlayerTopBar";
import { SettingsPanel } from "@/features/player/components/SettingsPanel";
import { SubtitleLayer } from "@/features/player/components/SubtitleLayer";
import { useChromeState } from "@/features/player/hooks/use-chrome-state";
import {
  DEFAULT_SUBTITLE_STYLE,
  PlayerPositionContext,
  type SubtitleStyle,
} from "@/features/player/hooks/use-player";
import {
  useGuestItem,
  useGuestSubtitles,
  useGuestTechnicalInfo,
} from "@/features/guest/hooks/use-guest";
import { useGuestPlayback } from "@/features/guest/hooks/use-guest-playback";
import { guestInvalidReason } from "@/features/guest/lib/guest-errors";
import { client } from "@/lib/client";
import { displayLanguage } from "@/lib/format";
import { itemDisplayTitle } from "@/lib/item-title";
import { strings } from "@/lib/strings";

const NOOP = () => {};
/** Stable empty props for the memoized SettingsPanel (guest has no alternate
 *  tracks, chapters, or per-user state). */
const NO_AUDIO_TRACKS: never[] = [];
const NO_CHAPTERS: never[] = [];

/** The guest player: the Mariner player chrome driven by a guest playback
 *  engine — no account, resume/next-up/markers/party, or per-user state. */
export function GuestPlayer() {
  const { token, id } = useParams({ from: "/share/$token/watch/$id" });
  const navigate = useNavigate();

  const item = useGuestItem(token, id);
  const tech = useGuestTechnicalInfo(token, id);
  const subtitles = useGuestSubtitles(token, id);
  const ready = item.status === "success";
  const chrome = useChromeState();

  const [subtitleId, setSubtitleId] = useState<string | null>(null);
  const [subtitleOffset, setSubtitleOffset] = useState(0);
  const [subtitleStyle, setSubtitleStyle] = useState<SubtitleStyle>(DEFAULT_SUBTITLE_STYLE);
  const selectedSubtitleTrack = subtitleId
    ? subtitles.data?.find((track) => track.id === subtitleId)
    : undefined;
  const burnSubtitleId =
    selectedSubtitleTrack?.burnable === true ? selectedSubtitleTrack.id : null;
  const playback = useGuestPlayback({
    token,
    itemId: id,
    ready,
    summary: tech.data?.summary ?? null,
    burnSubtitleId,
  });
  const canBurnIn = playback.mode === "hls";

  // The token-scoped VTT source — stable so the subtitle effect doesn't refetch.
  const fetchGuestTrack = useCallback(
    async (itemId: string, trackId: string): Promise<string> => {
      const res = await client.share.items.subtitles.getById.get(token, itemId, trackId, {
        parseAs: "text",
      });
      if (typeof res.data !== "string") {
        throw new Error("subtitle fetch failed");
      }
      return res.data;
    },
    [token],
  );

  // Preselect a default (or forced) servable track once.
  useEffect(() => {
    if (subtitleId !== null) return;
    const tracks = subtitles.data ?? [];
    const preferred =
      tracks.find((track) => track.is_default && track.servable) ??
      tracks.find((track) => track.forced && track.servable);
    if (preferred) setSubtitleId(preferred.id);
  }, [subtitles.data, subtitleId]);

  const subtitleOptions = useMemo(
    () =>
      (subtitles.data ?? []).map((track) => {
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
    [subtitles.data, canBurnIn],
  );

  const webvttSubtitleId = selectedSubtitleTrack?.servable ? selectedSubtitleTrack.id : null;

  const goBack = useCallback(() => {
    const seasonId = item.data?.season_id;
    if (seasonId) {
      void navigate({
        to: "/share/$token/season/$seasonId",
        params: { token, seasonId },
      });
    } else {
      void navigate({ to: "/share/$token", params: { token } });
    }
  }, [navigate, item.data?.season_id, token]);

  if (item.status === "pending") {
    return <LoadingState label={strings.common.loading} className="min-h-screen" />;
  }
  if (item.status === "error") {
    const reason = guestInvalidReason(item.error);
    const title =
      reason === "expired"
        ? strings.guest.expired
        : reason === "revoked"
          ? strings.guest.revoked
          : strings.guest.invalidLink;
    return (
      <div className="flex min-h-screen items-center justify-center bg-black p-6">
        <ErrorState
          title={title}
          action={
            <Button variant="outline" onClick={() => void navigate({ to: "/share/$token", params: { token } })}>
              {strings.common.back}
            </Button>
          }
        />
      </div>
    );
  }

  const media = playback.media;
  const showChrome = !chrome.idle || !media.playing || chrome.settingsOpen;
  const title = itemDisplayTitle(item.data) ?? strings.brand.name;

  const authTitle =
    playback.authError === "expired"
      ? strings.guest.expired
      : playback.authError === "revoked"
        ? strings.guest.revoked
        : strings.guest.invalidLink;

  const overlay = playback.authError ? (
    <div className="absolute inset-0 z-30 flex items-center justify-center bg-black/80 p-6">
      <ErrorState
        title={authTitle}
        action={
          <Button variant="outline" onClick={goBack}>
            {strings.guest.backToLibrary}
          </Button>
        }
      />
    </div>
  ) : media.videoError ? (
    <PlayerErrorOverlay variant="failure" message={media.videoError}>
      <Button variant="accent" onClick={() => playback.retry()}>
        {strings.player.retry}
      </Button>
    </PlayerErrorOverlay>
  ) : playback.ended ? (
    <div className="absolute inset-0 z-30 flex flex-col items-center justify-center gap-4 bg-black/70 p-6 text-center">
      <Button variant="accent" className="gap-2" onClick={() => playback.replay()}>
        {strings.guest.replay}
      </Button>
      <Button variant="outline" onClick={goBack}>
        {strings.guest.backToLibrary}
      </Button>
    </div>
  ) : media.preparingStream || media.buffering ? (
    <PlayerErrorOverlay variant="buffering" />
  ) : null;

  return (
    <PlayerPositionContext.Provider
      value={{
        position: media.position,
        duration: playback.duration,
        buffered: media.buffered,
        sessionStart: playback.sessionStart,
        seekingDisabled: false,
      }}
    >
      <div
        ref={playback.stageRef}
        className="fixed inset-0 z-50 overflow-hidden bg-black"
        onPointerMove={chrome.poke}
      >
        {/* eslint-disable-next-line jsx-a11y/media-has-caption -- guest captions render through the subtitle layer */}
      <video
          ref={playback.videoRef}
          className="h-full w-full bg-black object-contain"
          playsInline
          onClick={() => {
            chrome.poke();
            playback.togglePlay();
          }}
        />

        <SubtitleLayer
          itemId={id}
          trackId={webvttSubtitleId}
          offset={subtitleOffset}
          fetchTrack={fetchGuestTrack}
          style={subtitleStyle}
        />

        {overlay}

        <PlayerTopBar
          title={title}
          episodeLabel=""
          episodeName=""
          chromeVisible={showChrome}
          onBack={goBack}
          onClose={goBack}
        />

        <PlayerPlayButton
          visible={
            !media.playing &&
            !media.buffering &&
            !media.preparingStream &&
            !media.videoError &&
            !playback.authError &&
            !playback.ended
          }
          chromeVisible={showChrome}
          onPlay={() => playback.togglePlay()}
        />

        <div
          inert={!showChrome}
          className={
            showChrome
              ? "absolute inset-x-0 bottom-0 z-20 w-full p-gutter-desktop opacity-100 transition-opacity duration-300"
              : "pointer-events-none absolute inset-x-0 bottom-0 z-20 w-full p-gutter-desktop opacity-0 transition-opacity duration-300"
          }
          onPointerMove={chrome.poke}
        >
          <PlayerControls
            playing={media.playing}
            trickplay={null}
            volume={media.volume}
            muted={media.muted}
            isFullscreen={media.isFullscreen}
            onTogglePlay={() => playback.togglePlay()}
            onSeek={(seconds) => playback.seek(seconds)}
            onVolumeChange={(value) => playback.setVolume(value)}
            onToggleMute={() => playback.toggleMute()}
            onOpenSettings={chrome.openSettings}
            onOpenSubtitles={chrome.openSubtitles}
            onToggleFullscreen={() => playback.toggleFullscreen()}
            onReplay={() => playback.replay()}
            onForward={() => playback.forward()}
          />
        </div>

        <SettingsPanel
          open={chrome.settingsOpen}
          onClose={chrome.closeSettings}
          initialTab={chrome.settingsTab}
          qualities={playback.qualityLevels}
          activeQuality={playback.activeQuality}
          onQualityChange={(value) => playback.setQuality(value)}
          qualityControllable={playback.qualityControllable}
          explanation={playback.explanation}
          audioTracks={NO_AUDIO_TRACKS}
          activeAudio={null}
          onAudioChange={NOOP}
          subtitleTracks={subtitleOptions}
          activeSubtitle={subtitleId}
          onSubtitleChange={setSubtitleId}
          subtitleOffset={subtitleOffset}
          onSubtitleOffsetChange={setSubtitleOffset}
          subtitleStyle={subtitleStyle}
          onSubtitleStyleChange={setSubtitleStyle}
          chapters={NO_CHAPTERS}
          onChapterSelect={(seconds) => playback.seek(seconds)}
        />
      </div>
    </PlayerPositionContext.Provider>
  );
}
