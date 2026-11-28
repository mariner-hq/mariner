import { Heart, MoreHorizontal, Play } from "lucide-react";
import type { ReactNode } from "react";
import { DropdownMenu } from "@/components/ui/DropdownMenu";
import { ArtImage } from "@/components/ui/ArtImage";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { Progress } from "@/components/ui/Progress";
import { useSetPosterHover } from "@/components/media/PosterHoverProvider";
import { useEpisodePoster } from "@/hooks/use-episode-poster";
import { itemPosterAspect } from "@/lib/constants";
import { itemDisplayTitle } from "@/lib/item-title";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** The artwork-card surface — the subset of an entry the card renders. Both
 *  `ItemResponse` (movies/music) and `ShowResponse` (TV) satisfy it
 *  structurally, so the same card serves every library grid. */
export interface PosterCardData {
  id: string;
  title: string | null;
  /** Short synopsis — shown in the hover overlay when present. */
  overview?: string | null;
  poster_url?: string | null;
  /** Server-side art-resolution marker (home-feed payloads): the episode →
   *  season → show poster chain was already walked, so card artwork is final
   *  and the client never opens a follow-up season/show request. */
  art_chain_resolved?: boolean;
  /** Release year — the default meta line when `meta` is not given. */
  year?: number | null;
  /** Corner favorite state (movies only). */
  favorited?: boolean;
  /** TV/music markers driving the poster aspect (episodes/albums). */
  season_id?: string | null;
  album_id?: string | null;
  /** Episode number — drives the localized "Episode N" fallback for
   *  unnamed episodes (empty-title marker). */
  episode_number?: number | null;
}

export interface PosterCardProps {
  item: PosterCardData;
  /** Watched fraction 0–1; renders the progress bar under the art. */
  progress?: number;
  /** Custom meta line (defaults to the release year). */
  meta?: string;
  /** Override the poster aspect ratio (defaults to `itemPosterAspect(item)`,
   *  which is 2:3, 16:9, or 1:1 by media kind). A mixed grid that wants a
   *  uniform look (e.g. favorites mixing movies and TV episodes) can force one
   *  aspect for every card. */
  aspect?: string;
  onClick?: () => void;
  onPlay?: () => void;
  onFavorite?: () => void;
  /** Overflow-menu content (e.g. <ItemActionMenu/>); renders the "⋯" trigger. */
  menuContent?: ReactNode;
  className?: string;
  /** Eagerly load + synchronously decode the poster. Horizontal strips set
   *  this: Chromium can leave lazy, async-decoded images inside `overflow-x`
   *  strips unpainted (a black frame) until the next repaint — fetching
   *  eagerly and decoding synchronously removes that race for strip artwork
   *  (grids keep lazy/async; see MediaRow). */
  eager?: boolean;
}

const placeholder = <MissingArtwork className="h-full w-full" />;

export function PosterCard({
  item,
  progress,
  meta,
  aspect,
  onClick,
  onPlay,
  onFavorite,
  menuContent,
  className,
  eager = false,
}: PosterCardProps) {
  const setHoveredSrc = useSetPosterHover();
  // Episodes without art fall back to the season, then the show (UI-only);
  // movies/shows/albums have no season_id and short-circuit to their own art.
  const posterUrl = useEpisodePoster(item);
  const posterAspect = aspect ?? itemPosterAspect(item);
  const metaText = meta ?? (item.year ? String(item.year) : undefined);
  const displayTitle = itemDisplayTitle(item);
  // The whole-card button navigates to the detail page; the hover play button
  // starts playback — they must not share an accessible name.
  const openLabel = strings.itemActions.openDetails(displayTitle ?? item.id);
  const playLabel = strings.itemActions.playTitle(displayTitle ?? item.id);

  const art = (
    <ArtImage
      src={posterUrl}
      alt={displayTitle ?? item.id}
      fallback={placeholder}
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
      <div
        className={cn(
          "poster-card-art relative mb-2 overflow-hidden rounded-lg border border-outline-variant/20 bg-surface-container shadow-sm transition-transform duration-200 group-hover:-translate-y-0.5",
          posterAspect,
        )}
      >
        {onClick ? (
          <button type="button" onClick={onClick} aria-label={openLabel} className="absolute inset-0 h-full w-full">
            {art}
          </button>
        ) : (
          art
        )}

        {/* Hover overlay — the play affordance plus a title/overview summary.
            visibility (not just opacity) gates it so hidden controls never
            trap tab focus or catch clicks; on touch the card's tap navigates
            to detail (design-system.md §13). Deliberately hover-only: a
            focus-within reveal kept the overlay stuck after the corner "⋯"
            menu closed (focus stayed inside the card), so the center overlay
            no longer listens to focus. transition-fade-hide (index.css) is
            the deliberate "fade, then hide" pattern — stock utilities can't
            express it. */}
        <div className="pointer-events-none invisible absolute inset-0 flex flex-col items-center justify-center gap-2 bg-overlay-scrim opacity-0 backdrop-blur-sm transition-fade-hide duration-150 group-hover:visible group-hover:opacity-100">
          {onPlay && (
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
          )}
          {displayTitle && (
            <p className="line-clamp-1 px-4 text-center text-sm font-medium text-on-surface">{displayTitle}</p>
          )}
          {item.overview && (
            <p className="line-clamp-2 px-4 text-center text-label-md text-on-surface-variant">{item.overview}</p>
          )}
        </div>

        {/* Corner actions — favorite + overflow menu. Always reachable on
            touch; hover-revealed on desktop (and while the card has focus). */}
        {(onFavorite || menuContent) && (
          <div className="absolute right-2 top-2 flex flex-col gap-2 opacity-100 transition-fade-hide duration-150 lg:invisible lg:opacity-0 lg:group-hover:visible lg:group-hover:opacity-100 lg:group-focus-within:visible lg:group-focus-within:opacity-100">
            {onFavorite && (
              <button
                type="button"
                aria-label={item.favorited ? strings.itemActions.removeFavorite : strings.itemActions.addFavorite}
                onClick={(event) => {
                  event.stopPropagation();
                  onFavorite();
                }}
                className={cn(
                  "flex h-8 w-8 items-center justify-center rounded-full bg-surface-container/50 text-on-surface backdrop-blur-md transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring hover:text-accent-sea-glass",
                  item.favorited && "text-accent-sea-glass",
                )}
              >
                <Heart className={cn("h-4 w-4", item.favorited && "fill-current")} />
              </button>
            )}
            {menuContent && (
              <DropdownMenu
                label={strings.itemActions.moreActions(displayTitle ?? item.id)}
                trigger={
                  <span className="flex h-8 w-8 items-center justify-center rounded-full bg-surface-container/50 text-on-surface backdrop-blur-md transition-colors hover:text-accent-sea-glass">
                    <MoreHorizontal className="h-4 w-4" />
                  </span>
                }
              >
                {menuContent}
              </DropdownMenu>
            )}
          </div>
        )}

        {typeof progress === "number" && (
          <div className="absolute bottom-0 left-0 w-full">
            <Progress value={progress * 100} />
          </div>
        )}
      </div>

      <h3 className="truncate text-body-md font-medium text-on-surface">{displayTitle}</h3>
      {metaText && <p className="mt-0.5 text-label-md text-on-surface-variant">{metaText}</p>}
    </div>
  );
}
