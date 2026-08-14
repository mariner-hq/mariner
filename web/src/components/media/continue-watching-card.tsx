import { Play } from "lucide-react";
import { MissingArtwork } from "@/components/media/missing-artwork";
import type { PosterCardData } from "@/components/media/poster-card";
import { ArtImage } from "@/components/ui/art-image";
import { Progress } from "@/components/ui/progress";
import { useSetPosterHover } from "@/components/media/poster-hover";
import { formatRemaining } from "@/lib/format";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

export interface ContinueWatchingCardProps {
  item: PosterCardData & { runtime?: number | null };
  /** Watched fraction 0–1; renders the slim progress bar along the art's
   *  bottom edge and the "x min left" meta line. */
  progress?: number;
  onClick?: () => void;
  onPlay?: () => void;
  className?: string;
}

/** Wide 16:9 continue-watching card — landscape art, slim progress bar along
 *  the bottom edge, time-remaining meta, hover play (P3.3). */
export function ContinueWatchingCard({ item, progress, onClick, onPlay, className }: ContinueWatchingCardProps) {
  const setHoveredSrc = useSetPosterHover();
  const openLabel = strings.itemActions.openDetails(item.title ?? item.id);
  const playLabel = strings.itemActions.playTitle(item.title ?? item.id);
  const hasProgress = typeof progress === "number";
  const metaText =
    hasProgress && progress > 0 && item.runtime
      ? strings.home.minutesLeft(formatRemaining(item.runtime, progress))
      : item.year
        ? String(item.year)
        : undefined;

  const art = (
    <ArtImage
      src={item.poster_url}
      alt={item.title ?? item.id}
      fallback={<MissingArtwork className="h-full w-full" />}
      className="h-full w-full object-cover"
    />
  );

  return (
    <div
      className={cn("group w-full cursor-pointer", className)}
      // The shell's ambient backdrop echoes the art under the cursor.
      onMouseEnter={() => {
        if (item.poster_url) setHoveredSrc(item.poster_url);
      }}
      onMouseLeave={() => setHoveredSrc(null)}
    >
      <div className="relative mb-2 aspect-video overflow-hidden rounded-lg border border-outline-variant/30 bg-surface-container shadow-lg transition-transform duration-200 group-hover:-translate-y-0.5">
        {onClick ? (
          <button type="button" aria-label={openLabel} onClick={onClick} className="absolute inset-0 h-full w-full">
            {art}
          </button>
        ) : (
          art
        )}

        {/* Hover play overlay — visibility (not just opacity) gates it so
            hidden controls never trap focus (same pattern as PosterCard). */}
        {onPlay && (
          <div className="pointer-events-none invisible absolute inset-0 flex items-center justify-center bg-overlay-scrim opacity-0 backdrop-blur-sm transition-fade-hide duration-150 group-hover:visible group-hover:opacity-100 group-focus-within:visible group-focus-within:opacity-100">
            <button
              type="button"
              aria-label={playLabel}
              onClick={(event) => {
                event.stopPropagation();
                onPlay();
              }}
              className="pointer-events-auto flex h-12 w-12 items-center justify-center rounded-full bg-accent-sea-glass/20 text-accent-sea-glass shadow-lg backdrop-blur-md transition-all hover:bg-accent-sea-glass hover:text-on-primary"
            >
              <Play className="h-6 w-6 fill-current" />
            </button>
          </div>
        )}

        {hasProgress && (
          <div className="absolute bottom-0 left-0 w-full">
            <Progress value={progress * 100} />
          </div>
        )}
      </div>

      <h3 className="truncate text-body-md font-medium text-on-surface">{item.title}</h3>
      {metaText && <p className="mt-0.5 text-label-md text-on-surface-variant">{metaText}</p>}
    </div>
  );
}
