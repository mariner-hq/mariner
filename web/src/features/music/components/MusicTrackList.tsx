import { Link } from "@tanstack/react-router";
import { Pause, Play } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { formatTime } from "@/lib/format";
import { itemDisplayTitle } from "@/lib/item-title";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type Track = components["schemas"]["ItemSummaryResponse"];

export function MusicTrackList({
  tracks,
  activeId,
  playing,
  busy,
  onPlay,
}: {
  tracks: Track[];
  activeId?: string | null;
  playing: boolean;
  busy: boolean;
  onPlay: (id: string) => void;
}) {
  return (
    <ol className="divide-y divide-outline-variant/35">
      {tracks.map((track) => {
        const title = itemDisplayTitle(track) ?? strings.home.untitled;
        const duration = track.duration_seconds;
        const active = activeId === track.id;
        const canPause = active && playing;
        return (
          <li key={track.id} aria-current={active ? "true" : undefined} className="flex min-w-0 items-center gap-3 px-1 py-2 aria-[current=true]:text-accent-sea-glass sm:gap-4">
            {track.track_number != null && (
              <span className="shrink-0 text-body-md text-on-surface-variant tabular-nums">{track.track_number}</span>
            )}
            <Link to="/item/$id" params={{ id: track.id }} className="min-w-0 flex-1 wrap-break-word rounded-sm text-body-lg hover:underline">
              {title}
            </Link>
            {duration != null && duration > 0 && (
              <span className="shrink-0 text-body-md text-on-surface-variant tabular-nums">{formatTime(duration)}</span>
            )}
            {track.missing_since == null && (
              <Button
                type="button"
                size="icon"
                variant={active ? "accent" : "outline"}
                className="size-11 shrink-0 rounded-full"
                aria-label={canPause ? strings.player.pause : strings.home.playTrack(title, false)}
                disabled={busy}
                onClick={() => onPlay(track.id)}
              >
                {canPause ? <Pause className="size-4 fill-current" aria-hidden="true" /> : <Play className="size-4 fill-current" aria-hidden="true" />}
              </Button>
            )}
          </li>
        );
      })}
    </ol>
  );
}
