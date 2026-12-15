import { Music2, Pause, Play } from "lucide-react";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { ArtImage } from "@/components/ui/ArtImage";
import { Button } from "@/components/ui/Button";
import { useMusicAlbum } from "@/features/music/hooks/use-music";
import { itemDisplayTitle } from "@/lib/item-title";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

interface ListenSpotlightProps {
  item?: components["schemas"]["ItemResponse"];
  libraryName: string;
  label: string;
  resume: boolean;
  playing?: boolean;
  onBrowse: () => void;
  onDetails?: () => void;
  onPlay?: () => void;
}

export function ListenSpotlight({ item, libraryName, label, resume, playing, onBrowse, onDetails, onPlay }: ListenSpotlightProps) {
  const title = (item && itemDisplayTitle(item)) || libraryName;
  const album = useMusicAlbum(item?.album_id ?? "");

  return (
    <article className="home-listen flex min-w-0 flex-col gap-3 bg-surface-container">
      <p className="spotlight-label">
        <Music2 aria-hidden="true" />
        {label}
      </p>
      <button
        type="button"
        className="home-album-art mx-auto my-auto block aspect-square overflow-hidden rounded-lg shadow-xl transition-transform hover:scale-105"
        aria-label={onDetails ? strings.home.openTrackDetails(title) : strings.home.browseMusic}
        onClick={onDetails ?? onBrowse}
      >
          <ArtImage
            src={item?.poster_url}
            alt=""
            className="size-full object-cover"
            fallback={<MissingArtwork className="size-full" />}
          />
      </button>
      <div className="flex min-w-0 items-center justify-between gap-1">
        <div className="min-w-0 flex-1">
          <h2 className="line-clamp-2 wrap-break-word font-bold tracking-tight">{title}</h2>
          <p className="mt-0.5 truncate text-body-md text-on-surface-variant">{item ? album.data?.artist.name ?? libraryName : strings.home.browseMusic}</p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {onPlay && (
            <Button
              type="button"
              size="icon"
              variant="accent"
              className="size-11 rounded-full"
              aria-label={playing ? strings.player.pause : strings.home.playTrack(title, resume)}
              onClick={onPlay}
            >
              {playing ? <Pause className="size-4 fill-current" aria-hidden="true" /> : <Play className="size-4 fill-current" aria-hidden="true" />}
            </Button>
          )}
        </div>
      </div>
    </article>
  );
}
