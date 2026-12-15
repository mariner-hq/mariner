import { Pause, Play, RotateCw, SkipBack, SkipForward, X } from "lucide-react";
import { Link } from "@tanstack/react-router";
import { ArtImage } from "@/components/ui/ArtImage";
import { Button } from "@/components/ui/Button";
import { itemDisplayTitle } from "@/lib/item-title";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

export function MusicTransport({
  item,
  playing,
  error,
  previous,
  next,
  onToggle,
  onRetry,
  onClose,
}: {
  item: components["schemas"]["ItemResponse"] | null;
  playing: boolean;
  error: boolean;
  previous?: () => void;
  next?: () => void;
  onToggle: () => void;
  onRetry: () => void;
  onClose: () => void;
}) {
  const title = item && itemDisplayTitle(item);
  return (
    <aside aria-label={strings.music.player} className="flex items-center gap-1 rounded-2xl border border-outline-variant/40 bg-surface-container-high/95 p-2 text-on-surface shadow-xl backdrop-blur-xl sm:gap-2">
      {item && (
        <Link
          to={item.album_id ? "/album/$id" : "/item/$id"}
          params={{ id: item.album_id ?? item.id }}
          className="flex min-h-11 min-w-0 flex-1 items-center gap-2 rounded-md"
        >
          <ArtImage src={item.poster_url} alt="" className="hidden size-10 shrink-0 rounded-md object-cover sm:block" />
          <span className="min-w-0">
            <span className="block truncate text-body-md">{title || strings.home.untitled}</span>
            {error && <span role="alert" className="block text-label-md text-error">{strings.music.trackUnavailable}</span>}
          </span>
        </Link>
      )}
      {!item && <span className="min-w-0 flex-1 px-2 text-body-md text-on-surface-variant">{error ? strings.player.streamError : strings.common.loading}</span>}
      <Button type="button" size="icon" variant="ghost" className="size-11 shrink-0" aria-label={strings.music.previous} disabled={!previous} onClick={previous}>
        <SkipBack className="size-4" aria-hidden="true" />
      </Button>
      <Button
        type="button"
        size="icon"
        variant="accent"
        className="size-11 shrink-0 rounded-full"
        aria-label={error ? strings.error.retry : playing ? strings.player.pause : strings.player.play}
        onClick={error ? onRetry : onToggle}
      >
        {error ? <RotateCw className="size-4" aria-hidden="true" /> : playing
          ? <Pause className="size-4 fill-current" aria-hidden="true" />
          : <Play className="size-4 fill-current" aria-hidden="true" />}
      </Button>
      <Button type="button" size="icon" variant="ghost" className="size-11 shrink-0" aria-label={strings.music.next} disabled={!next} onClick={next}>
        <SkipForward className="size-4" aria-hidden="true" />
      </Button>
      <Button type="button" size="icon" variant="ghost" className="size-11 shrink-0" aria-label={strings.player.miniClose} onClick={onClose}>
        <X className="size-4" aria-hidden="true" />
      </Button>
    </aside>
  );
}
