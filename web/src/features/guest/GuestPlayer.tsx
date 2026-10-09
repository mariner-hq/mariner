import { useEffect, useRef, useState } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { ArrowLeft } from "lucide-react";
import type HlsType from "hls.js";
import type { components } from "@/types/api";
import { client } from "@/lib/client";
import { strings } from "@/lib/strings";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { LoadingState } from "@/components/ui/LoadingState";
import { ErrorState } from "@/components/ui/ErrorState";
import { decidePlaybackMode, type PlaybackMode } from "@/features/player/lib/direct-play";
import { useGuestHls, useGuestItem, useGuestTechnicalInfo } from "@/features/guest/hooks/use-guest";

type TechnicalSummary = components["schemas"]["TechnicalSummaryResponse"];

/** The guest direct/remux stream URL — the token-scoped sibling of the
 *  authenticated `/items/{id}/stream`. */
function guestStreamUrl(token: string, id: string, summary: TechnicalSummary | null, mode: PlaybackMode): string {
  const base = `/api/v1/share/${encodeURIComponent(token)}/items/${encodeURIComponent(id)}/stream`;
  if (mode !== "remux") return base;
  const params = new URLSearchParams({ container: "mp4" });
  if (summary?.video_codec) params.set("video_codec", summary.video_codec);
  if (summary?.audio_codec) params.set("audio_codec", summary.audio_codec);
  return `${base}?${params.toString()}`;
}

/**
 * A self-contained guest player: no account, no resume, no next-up, no
 * subtitles, no party. It picks direct/remux/HLS from the item's cached probe
 * (defaulting to HLS when unprobed) and plays through the token-scoped
 * endpoints. HLS sessions are token-bound and ended on unmount.
 */
export function GuestPlayer() {
  const { token, id } = useParams({ from: "/share/$token/watch/$id" });
  const navigate = useNavigate();
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const hlsRef = useRef<HlsType | null>(null);
  const [mode, setMode] = useState<PlaybackMode>(null);
  const [failed, setFailed] = useState(false);

  const item = useGuestItem(token, id);
  const tech = useGuestTechnicalInfo(token, id);

  // Decide direct/remux/HLS once the cached probe settles. A probe error or an
  // unprobed item falls back to HLS, which always works server-side.
  useEffect(() => {
    if (tech.isPending) return;
    const summary = tech.data?.summary ?? null;
    setMode(decidePlaybackMode(videoRef.current, summary));
  }, [tech.isPending, tech.data]);

  // HLS is minted only when the decision lands on it.
  const hls = useGuestHls(token, id, mode === "hls" ? 0 : null);

  // Attach the chosen source.
  useEffect(() => {
    const video = videoRef.current;
    if (!video || mode === null) return;

    if (mode === "direct" || mode === "remux") {
      video.src = guestStreamUrl(token, id, tech.data?.summary ?? null, mode);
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
          if (data.fatal) setFailed(true);
        });
        localHls.loadSource(hlsUrl);
        localHls.attachMedia(video);
      } else if (video.canPlayType("application/vnd.apple.mpegurl")) {
        // Safari native HLS.
        video.src = hlsUrl;
      } else {
        setFailed(true);
      }
    });

    return () => {
      destroyed = true;
      localHls?.destroy();
      if (hlsRef.current === localHls) hlsRef.current = null;
      video.removeAttribute("src");
      video.load();
    };
  }, [token, id, mode, hls.data?.master_playlist_url, tech.data?.summary]);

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

  if (item.status === "pending") {
    return <LoadingState label={strings.common.loading} className="min-h-screen" />;
  }
  if (item.status === "error") {
    return (
      <ErrorState
        title={strings.guest.expired}
        body={strings.guest.revoked}
        action={
          <button type="button" className="text-accent-sea-glass underline" onClick={() => void navigate({ to: "/share/$token", params: { token } })}>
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
        <h1 className="truncate text-body-md text-on-surface">{itemData.title ?? strings.brand.name}</h1>
      </header>
      <div className="relative flex flex-1 items-center justify-center">
        <video
          ref={videoRef}
          className="h-full max-h-[calc(100vh-4rem)] w-full bg-black"
          controls
          autoPlay
          playsInline
        />
        {failed && (
          <div className="absolute inset-x-0 bottom-16 flex justify-center">
            <ErrorState title={strings.player.streamError} className="rounded-lg bg-surface-container p-4" />
          </div>
        )}
      </div>
    </div>
  );
}
