import { Play } from "lucide-react";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import type { PosterCardData } from "@/components/media/PosterCard";
import { ArtImage } from "@/components/ui/ArtImage";
import { useSetPosterHover } from "@/components/media/PosterHoverProvider";
import { itemDisplayTitle } from "@/lib/item-title";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

export interface FeaturedCardProps {
  item: PosterCardData;
  /** Uppercase eyebrow line above the title (e.g. the first genre). */
  eyebrow?: string;
  /** Meta line under the title (e.g. "2024 · 2h 18m"). */
  meta?: string;
  onClick?: () => void;
  onPlay?: () => void;
  className?: string;
}

export function FeaturedCard({ item, eyebrow, meta, onClick, onPlay, className }: FeaturedCardProps) {
  const setHoveredSrc = useSetPosterHover();
  const displayTitle = itemDisplayTitle(item);
  const openLabel = strings.itemActions.openDetails(displayTitle ?? item.id);
  const playLabel = strings.itemActions.playTitle(displayTitle ?? item.id);

  const art = (
    <ArtImage
      src={item.poster_url}
      alt={displayTitle ?? item.id}
      loading="eager"
      fallback={<MissingArtwork className="h-full w-full" />}
      className="h-full w-full object-cover transition-transform duration-500 group-hover:scale-105"
    />
  );

  return (
    <div
      className={cn(
        "group relative h-56 overflow-hidden rounded-2xl border border-outline-variant/40 bg-surface-container shadow-xl transition-colors duration-300 hover:border-accent-sea-glass/40 lg:h-64",
        className,
      )}
      // The shell's ambient backdrop echoes the art under the cursor.
      onMouseEnter={() => {
        if (item.poster_url) setHoveredSrc(item.poster_url);
      }}
      onMouseLeave={() => setHoveredSrc(null)}
    >
      {onClick ? (
        <button type="button" aria-label={openLabel} onClick={onClick} className="absolute inset-0 h-full w-full">
          {art}
        </button>
      ) : (
        art
      )}
      <div className="pointer-events-none absolute inset-0 bg-linear-to-t from-background via-background/40 to-transparent" />

      <div className="pointer-events-none absolute inset-x-0 bottom-0 flex flex-col justify-end p-5">
        {eyebrow && (
          <span className="text-label-md uppercase tracking-widest text-accent-sea-glass">{eyebrow}</span>
        )}
        <h3 className="mt-1 text-headline-md font-headline-md text-on-surface">{displayTitle}</h3>
        {meta && <p className="mt-1 text-label-md text-on-surface-variant">{meta}</p>}
      </div>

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
            className="pointer-events-auto flex h-14 w-14 items-center justify-center rounded-full bg-accent-sea-glass/20 text-accent-sea-glass shadow-lg backdrop-blur-md transition-all hover:bg-accent-sea-glass hover:text-on-primary"
          >
            <Play className="h-7 w-7 fill-current" />
          </button>
        </div>
      )}
    </div>
  );
}
