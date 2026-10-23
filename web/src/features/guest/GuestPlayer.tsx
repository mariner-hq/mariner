import { useEffect, useRef, useState } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { ArrowLeft, Play, RotateCcw } from "lucide-react";
import type HlsType from "hls.js";
import type { components } from "@/types/api";
import { client } from "@/lib/client";
import { strings } from "@/lib/strings";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { Button } from "@/components/ui/Button";
import { LoadingState } from "@/components/ui/LoadingState";
import { ErrorState } from "@/components/ui/ErrorState";
import { explainPlaybackMode, type PlaybackMode } from "@/features/player/lib/direct-play";
import {
  useGuestHls,
  useGuestItem,
  useGuestSubtitles,
  useGuestTechnicalInfo,
} from "@/features/guest/hooks/use-guest";
import { guestInvalidReason } from "@/features/guest/lib/guest-errors";

type TechnicalSummary = components["schemas"]["TechnicalSummaryResponse"];

/** The guest direct/remux stream URL — the token-scoped sibling of the
 *  authenticated `/items/{id}/stream`. */
function guestStreamUrl(
  token: string,
  id: string,
  summary: TechnicalSummary | null,
  mode: PlaybackMode,
): string {
  const base = `/api/v1/share/${encodeURIComponent(token)}/items/${encodeURIComponent(id)}/stream`;
  if (mode !== "remux") return base;
  const params = new URLSearchParams({ container: "mp4" });
  if (summary?.video_codec) params.set("video_codec", summary.video_codec);
  if (summary?.audio_codec) params.set("audio_codec", summary.audio_codec);
  return `${base}?${params.toString()}`;
}

type Phase = "loading" | "ready" | "error";

/** Start playback without ever throwing: autoplay rejection (and jsdom's
 *  unimplemented `play()`) is expected — the tap-to-play overlay covers it. */
function safePlay(video: HTMLVideoElement | null): void {
  if (!video) return;
  try {
    // jsdom returns undefined from `play()`; browsers return a Promise.
    const result = video.play() as Promise<void> | undefined;
    if (result) void result.catch(() => undefined);
  } catch {
    // Autoplay blocked / not implemented — the overlay handles it.
  }
}

/**
 * A self-contained guest player: no account, no resume, no next-up, no party.
 * It picks direct/remux/HLS from the item's cached probe (defaulting to HLS
 * when unprobed), plays through the token-scoped endpoints, offers subtitles,
 * and degrades honestly: a spinner while preparing, a tap-to-play overlay when
 * autoplay is blocked, and a retry on failure.
 */
export function GuestPlayer() {
  const { token, id } = useParams({ from: "/share/$token/watch/$id" });
  const navigate = useNavigate();
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const hlsRef = useRef<HlsType | null>(null);

  const [mode, setMode] = useState<PlaybackMode>(null);
  const [phase, setPhase] = useState<Phase>("loading");
  const [playing, setPlaying] = useState(false);
  const [ended, setEnded] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const [subtitleId, setSubtitleId] = useState("off");

  const item = useGuestItem(token, id);
  const tech = useGuestTechnicalInfo(token, id);
  const subtitles = useGuestSubtitles(token, id);
  const servableTracks = (subtitles.data ?? []).filter((track) => track.servable);

  // Decide direct/remux/HLS once the cached probe settles (again on retry).
  // `item.status` is a dependency because the `<video>` only mounts after the
  // item resolves — deciding before then would run `explainPlaybackMode(null)`
  // and force HLS for direct-playable media.
  useEffect(() => {
    if (tech.status === "pending" || item.status !== "success") return;
    const summary = tech.data?.summary ?? null;
    setMode(explainPlaybackMode(videoRef.current, summary).mode);
  }, [tech.status, tech.data, item.status, reloadKey]);

  const hls = useGuestHls(token, id, mode === "hls" ? 0 : null);

  // Reset the transient state whenever the source decision changes or a retry
  // is requested.
  useEffect(() => {
    setPhase("loading");
    setEnded(false);
  }, [mode, reloadKey]);

  // A failed HLS mint (busy/rate-limited/network) is a real error, not a hang.
  useEffect(() => {
    if (mode === "hls" && hls.isError) setPhase("error");
  }, [mode, hls.isError]);

  // Native media-event listeners (the authenticated player's pattern): React's
  // synthetic media events don't fire reliably for the non-bubbling ones.
  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    const onReady = () => setPhase((current) => (current === "error" ? current : "ready"));
    const onError = () => setPhase("error");
    const onPlay = () => {
      setPlaying(true);
      setEnded(false);
    };
    const onPause = () => setPlaying(false);
    const onEnded = () => {
      setPlaying(false);
      setEnded(true);
    };
    video.addEventListener("canplay", onReady);
    video.addEventListener("loadeddata", onReady);
    video.addEventListener("error", onError);
    video.addEventListener("play", onPlay);
    video.addEventListener("pause", onPause);
    video.addEventListener("ended", onEnded);
    return () => {
      video.removeEventListener("canplay", onReady);
      video.removeEventListener("loadeddata", onReady);
      video.removeEventListener("error", onError);
      video.removeEventListener("play", onPlay);
      video.removeEventListener("pause", onPause);
      video.removeEventListener("ended", onEnded);
    };
  }, [token, id, item.status]);

  // Attach the chosen source.
  useEffect(() => {
    const video = videoRef.current;
    if (!video || mode === null) return;

    if (mode === "direct" || mode === "remux") {
      video.src = guestStreamUrl(token, id, tech.data?.summary ?? null, mode);
      video.load();
      safePlay(video);
      return;
    }

    const hlsUrl = hls.data?.master_playlist_url;
    if (!hlsUrl) return;

    let destroyed = false;
    let localHls: HlsType | null = null;
    void import("hls.js").then(async (module) => {
      if (destroyed) return;
      const Hls = module.default;
      if (Hls.isSupported()) {
        localHls = new Hls();
        hlsRef.current = localHls;
        localHls.on(Hls.Events.ERROR, (_event, data) => {
          if (data.fatal) setPhase("error");
        });
        localHls.loadSource(hlsUrl);
        localHls.attachMedia(video);
        safePlay(video);
      } else if (video.canPlayType("application/vnd.apple.mpegurl")) {
        // Safari native HLS.
        video.src = hlsUrl;
        safePlay(video);
      } else {
        setPhase("error");
      }
    });

    return () => {
      destroyed = true;
      localHls?.destroy();
      if (hlsRef.current === localHls) hlsRef.current = null;
      video.removeAttribute("src");
      video.load();
    };
  }, [token, id, mode, hls.data?.master_playlist_url, tech.data?.summary, reloadKey]);

  // Reflect the chosen subtitle track onto the native text tracks. One
  // `<track>` is rendered per servable track, so the lists are index-aligned.
  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    // jsdom (tests) omits `textTracks`; guard so the effect is a no-op there.
    const textTracks = video.textTracks as TextTrackList | undefined;
    if (!textTracks) return;
    const enabled = (subtitles.data ?? []).filter((track) => track.servable);
    for (let index = 0; index < textTracks.length; index += 1) {
      const trackId = index < enabled.length ? enabled[index].id : undefined;
      textTracks[index].mode = trackId === subtitleId ? "showing" : "disabled";
    }
  }, [subtitleId, subtitles.data]);

  // Preselect a default track once.
  useEffect(() => {
    if (subtitleId !== "off") return;
    const preferred = servableTracks.find((track) => track.is_default);
    if (preferred) setSubtitleId(preferred.id);
  }, [servableTracks, subtitleId]);

  // End the HLS session when leaving, so an abandoned transcode releases its
  // slot immediately (mirrors the authenticated player).
  useEffect(() => {
    const sessionId = hls.data?.session_id;
    return () => {
      if (sessionId) {
        void client.share.hls.deleteById.delete(token, sessionId, { keepalive: true });
      }
    };
  }, [token, hls.data?.session_id]);

  function retry() {
    setPhase("loading");
    setEnded(false);
    if (mode === "hls") void hls.refetch();
    setReloadKey((key) => key + 1);
  }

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
      <ErrorState
        title={title}
        action={
          <button
            type="button"
            className="text-accent-sea-glass underline"
            onClick={() => void navigate({ to: "/share/$token", params: { token } })}
          >
            {strings.common.back}
          </button>
        }
        className="min-h-screen"
      />
    );
  }
  const itemData = item.data;

  return (
    <div className="flex min-h-screen flex-col bg-black">
      <header className="flex h-16 items-center gap-3 border-b border-outline-variant bg-surface px-gutter-mobile md:px-gutter-desktop">
        <button
          type="button"
          aria-label={strings.common.back}
          onClick={() => void navigate({ to: "/share/$token", params: { token } })}
          className="rounded-full p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
        >
          <ArrowLeft className="h-5 w-5" />
        </button>
        <span className="flex items-center gap-2 text-accent-sea-glass">
          <MarinerLogo size={24} aria-hidden="true" />
        </span>
        <h1 className="truncate text-body-md text-on-surface">
          {itemData.title ?? strings.brand.name}
        </h1>
        {servableTracks.length > 0 && (
          <select
            aria-label={strings.guest.subtitles}
            value={subtitleId}
            onChange={(event) => setSubtitleId(event.target.value)}
            className="ml-auto rounded-md border border-outline-variant bg-surface-container px-2 py-1 text-label-md text-on-surface"
          >
            <option value="off">{strings.guest.subtitlesOff}</option>
            {servableTracks.map((track) => (
              <option key={track.id} value={track.id}>
                {track.title ?? track.language ?? strings.guest.subtitles}
              </option>
            ))}
          </select>
        )}
      </header>

      <div className="relative flex flex-1 items-center justify-center">
        <video
          ref={videoRef}
          className="h-full w-full bg-black"
          controls
          autoPlay
          playsInline
        >
          {servableTracks.map((track) => (
            <track
              key={track.id}
              kind="subtitles"
              src={`/api/v1/share/${encodeURIComponent(token)}/items/${encodeURIComponent(id)}/subtitles/${encodeURIComponent(track.id)}`}
              srcLang={track.language ?? "und"}
              label={track.title ?? track.language ?? strings.guest.subtitles}
            />
          ))}
        </video>

        {phase === "loading" && (
          <div className="pointer-events-none absolute inset-0 flex items-center justify-center">
            <span
              className="h-12 w-12 animate-spin rounded-full border-4 border-on-surface-variant/40 border-t-accent-sea-glass"
              role="status"
              aria-label={strings.player.buffering}
            />
          </div>
        )}

        {phase === "error" && (
          <div className="absolute inset-0 flex items-center justify-center bg-black/60 p-4">
            <ErrorState
              title={strings.player.streamError}
              action={
                <Button variant="accent" className="gap-2" onClick={() => retry()}>
                  <RotateCcw className="h-4 w-4" aria-hidden="true" />
                  {strings.guest.retryPlayback}
                </Button>
              }
            />
          </div>
        )}

        {phase === "ready" && !playing && !ended && (
          <button
            type="button"
            onClick={() => safePlay(videoRef.current)}
            className="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-black/40 text-on-surface"
          >
            <span className="flex h-16 w-16 items-center justify-center rounded-full bg-accent-sea-glass text-primary-container">
              <Play className="h-8 w-8 fill-current" aria-hidden="true" />
            </span>
            <span className="text-body-md">{strings.guest.tapToPlay}</span>
          </button>
        )}

        {ended && (
          <div className="absolute inset-0 flex flex-col items-center justify-center gap-4 bg-black/70 p-4 text-center">
            <Button variant="accent" className="gap-2" onClick={() => safePlay(videoRef.current)}>
              <RotateCcw className="h-4 w-4" aria-hidden="true" />
              {strings.guest.replay}
            </Button>
            <Button variant="outline" onClick={() => void navigate({ to: "/share/$token", params: { token } })}>
              {strings.guest.backToLibrary}
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}
