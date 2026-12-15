import { useEffect, useRef, useState } from "react";
import { useMusicPlayback } from "@/features/player/hooks/use-music-playback";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";

const QUEUE_PAGE_SIZE = 100;

async function loadAlbumQueue(id: string, signal: AbortSignal) {
  const tracks = new Set<string>();
  let offset = 0;
  for (;;) {
    const page = assertOk(await client.music.albums.items.get(id, { offset, limit: QUEUE_PAGE_SIZE }, { signal }));
    for (const track of page.items) {
      if (track.missing_since == null) tracks.add(track.id);
    }

    offset += page.items.length;
    if (offset >= page.total) return Array.from(tracks);
    if (page.items.length === 0) throw new Error("Album pagination stopped before reaching the total");
  }
}

function shuffleTracks(tracks: string[]) {
  for (let index = tracks.length - 1; index > 0; index--) {
    const random = Math.floor(Math.random() * (index + 1));
    const selected = tracks[random];
    tracks[random] = tracks[index];
    tracks[index] = selected;
  }
}

export function useAlbumPlayback(albumId: string) {
  const playback = useMusicPlayback();
  const playbackRef = useRef(playback);
  const inFlight = useRef<AbortController | null>(null);
  const [status, setStatus] = useState<"idle" | "loading" | "error">("idle");

  useEffect(() => {
    playbackRef.current = playback;
  }, [playback]);

  useEffect(() => () => {
    inFlight.current?.abort();
    inFlight.current = null;
  }, [albumId]);

  async function play(options?: { trackId?: string; shuffle?: boolean }) {
    if (!playback || inFlight.current) return;
    const request = new AbortController();
    inFlight.current = request;
    setStatus("loading");

    try {
      const tracks = await loadAlbumQueue(albumId, request.signal);
      if (request.signal.aborted) return;
      if (options?.shuffle) shuffleTracks(tracks);
      const index = options?.trackId ? tracks.indexOf(options.trackId) : 0;
      if (!tracks[index]) {
        setStatus("error");
        return;
      }
      playbackRef.current?.play(tracks, index);
      setStatus("idle");
    } catch {
      if (!request.signal.aborted) setStatus("error");
    } finally {
      if (inFlight.current === request) inFlight.current = null;
    }
  }

  return {
    play,
    status,
    activeId: playback?.activeId,
    playing: playback?.playing ?? false,
    toggle: playback?.toggle,
  };
}
