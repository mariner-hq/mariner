import { Play } from "lucide-react";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import type { PosterCardData } from "@/components/media/PosterCard";
import { ArtImage } from "@/components/ui/ArtImage";
import { Progress } from "@/components/ui/Progress";
import { useSetPosterHover } from "@/components/media/PosterHoverProvider";
import { useEpisodePoster } from "@/hooks/use-episode-poster";
import { formatRemaining } from "@/lib/format";
import { itemDisplayTitle } from "@/lib/item-title";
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

/** Wide 16:9 continue-watching card — title sits on the art over a bottom
 *  scrim with a slim progress bar anchored to the thumbnail's bottom edge and
 *  a translucent "Continue" pill revealed on hover/focus (cinema home spec). */
export function ContinueWatchingCard({ item, progress, onClick, onPlay, className }: ContinueWatchingCardProps) {
  const setHoveredSrc = useSetPosterHover();
  // Continue-watching is file-level, so episodes appear here too — fall back
  // to the season, then the show, when an episode has no art (UI-only).
  const posterUrl = useEpisodePoster(item);
  const displayTitle = itemDisplayTitle(item);
  const openLabel = strings.itemActions.openDetails(displayTitle ?? item.id);
  const playLabel = strings.itemActions.playTitle(displayTitle ?? item.id);
  const hasProgress = typeof progress === "number";
  const metaText =
    hasProgress && progress > 0 && item.runtime
      ? strings.home.minutesLeft(formatRemaining(item.runtime, progress))
      : item.year
        ? String(item.year)
        : undefined;

  const art = (
    <ArtImage
      src={posterUrl}
      alt={displayTitle ?? item.id}
      fallback={<MissingArtwork className="h-full w-full" />}
      className="h-full w-full object-cover"
    />
  );

  return (
    <div
      className={cn("group w-full cursor-pointer", className)}
      // The shell's ambient backdrop echoes the art under the cursor.
      onMouseEnter={() => {
        if (posterUrl) setHoveredSrc(posterUrl);
      }}
      onMouseLeave={() => setHoveredSrc(null)}
    >
      <div className="relative aspect-video overflow-hidden rounded-xl border border-outline-variant/30 bg-surface-container shadow-lg transition-transform duration-200 group-hover:-translate-y-0.5">
        {onClick ? (
          <button type="button" aria-label={openLabel} onClick={onClick} className="absolute inset-0 h-full w-full">
            {art}
          </button>
        ) : (
          art
        )}

        {/* Bottom scrim — keeps the on-art title legible over bright stills. */}
        <div className="pointer-events-none absolute inset-0 bg-linear-to-t from-background/95 via-background/35 to-transparent" />

        {/* Hover play overlay — visibility (not just opacity) gates it so
            hidden controls never trap focus (same pattern as PosterCard). */}
        {onPlay && (
          <div className="pointer-events-none invisible absolute inset-0 flex items-center justify-center bg-overlay-scrim/40 opacity-0 backdrop-blur-sm transition-fade-hide duration-150 group-hover:visible group-hover:opacity-100 group-focus-within:visible group-focus-within:opacity-100">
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

        {/* Title + time-remaining cluster, anchored to the card's bottom edge
            (above the progress bar). */}
        <div className="pointer-events-none absolute inset-x-0 bottom-0 flex items-end justify-between gap-3 p-3">
          <div className="min-w-0">
            {displayTitle && (
              <p className="truncate text-sm font-semibold text-on-surface drop-shadow">{displayTitle}</p>
            )}
            {metaText && (
              <p className="mt-0.5 text-label-md text-on-surface-variant drop-shadow">{metaText}</p>
            )}
          </div>
          {onPlay && hasProgress && (
            <span
              aria-hidden="true"
              className="invisible flex shrink-0 items-center gap-1 rounded-full border border-white/15 bg-black/60 px-2.5 py-1 text-label-md font-medium text-on-surface opacity-0 backdrop-blur-sm transition-fade-hide duration-150 group-hover:visible group-hover:opacity-100 group-focus-within:visible group-focus-within:opacity-100"
            >
              <Play className="h-3 w-3 fill-current" />
              {strings.home.continueAction}
            </span>
          )}
        </div>

        {hasProgress && (
          <div className="absolute bottom-0 left-0 w-full">
            <Progress value={progress * 100} />
          </div>
        )}
      </div>
    </div>
  );
}
