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
  item: PosterCardData & { runtime?: number | null; backdrop_url?: string | null };
  /** Rail context line (`Show · S2E5`) — replaces the year/time-left meta and joins the accessible name. */
  context?: string;
  /** Watched fraction 0–1; also drives the "x min left" meta line. */
  progress?: number;
  onClick?: () => void;
  onPlay?: () => void;
  className?: string;
  /** Eagerly load + synchronously decode the art (horizontal strips — same Chromium black-frame reason as PosterCard). */
  eager?: boolean;
}

/** Keep playback reachable on touch screens and the caption clear of the art. */
export function ContinueWatchingCard({ item, context, progress, onClick, onPlay, className, eager = false }: ContinueWatchingCardProps) {
  const setHoveredSrc = useSetPosterHover();
  // Continue-watching is file-level, so episodes appear here too — fall back to the
  // season, then the show, when an episode has no art (UI-only).
  const poster = useEpisodePoster(item);
  const posterUrl = item.backdrop_url || poster;
  const displayTitle = itemDisplayTitle(item);
  const hasProgress = typeof progress === "number";
  const accessibleTitle =
    context && displayTitle ? `${context} · ${displayTitle}` : (displayTitle ?? item.id);
  const openLabel = strings.itemActions.openDetails(accessibleTitle);
  const playLabel = strings.itemActions.playTitle(accessibleTitle);
  const metaText =
    context ??
    (hasProgress && progress > 0 && item.runtime
      ? strings.home.minutesLeft(formatRemaining(item.runtime, progress))
      : item.year
        ? String(item.year)
        : undefined);

  const art = (
    <ArtImage
      thumbnail
      src={posterUrl}
      alt={displayTitle ?? item.id}
      fallback={<MissingArtwork className="h-full w-full" />}
      loading={eager ? "eager" : "lazy"}
      decoding={eager ? "sync" : "async"}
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
      <div className="relative aspect-video overflow-hidden rounded-xl border border-outline-variant/30 bg-surface-container shadow-lg transition-transform duration-200 motion-allowed:group-hover:-translate-y-0.5">
        {onClick ? (
          <button type="button" aria-label={openLabel} onClick={onClick} className="absolute inset-0 h-full w-full">
            {art}
          </button>
        ) : (
          art
        )}

        <div className="pointer-events-none absolute inset-0 bg-linear-to-t from-overlay-scrim to-transparent to-55%" />
        {onPlay && (
            <button
              type="button"
              aria-label={playLabel}
              onClick={(event) => {
                event.stopPropagation();
                onPlay();
              }}
              className="absolute bottom-2 start-2 grid size-11 place-items-center rounded-full text-on-media transition-colors hover:bg-accent-sea-glass hover:text-on-primary"
            >
              <span className="grid size-8 place-items-center rounded-full border border-on-media/50 bg-overlay-scrim/40">
                <Play className="size-4 fill-current" />
              </span>
            </button>
        )}

        {!context && metaText && (
          <p className="pointer-events-none absolute end-4 bottom-5 text-label-md font-medium text-on-media tabular-nums">{metaText}</p>
        )}

        {hasProgress && (
          <div className="absolute bottom-0 start-0 w-full">
            <Progress value={progress * 100} />
          </div>
        )}
      </div>
      {displayTitle && <h3 className="mt-2 truncate text-body-lg font-semibold tracking-tight text-on-surface">{displayTitle}</h3>}
      {context && <p className="truncate text-body-md text-on-surface-variant">{context}</p>}
    </div>
  );
}
