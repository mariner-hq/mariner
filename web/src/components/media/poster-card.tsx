import { Film, Heart, MoreHorizontal, Play } from "lucide-react";
import type { ReactNode } from "react";
import { DropdownMenu } from "@/components/ui/dropdown-menu";
import type { components } from "@/types/api";
import { WavePattern } from "@/components/wave-pattern";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

type ItemResponse = components["schemas"]["ItemResponse"];

const ASPECT_BY_LIBRARY: Record<string, string> = {
  "lib-tv": "aspect-video",
  "lib-music": "aspect-square",
};

export interface PosterCardProps {
  item: ItemResponse;
  /** Watched fraction 0–1; renders the progress bar under the art. */
  progress?: number;
  /** Custom meta line (defaults to the release year). */
  meta?: string;
  onClick?: () => void;
  onPlay?: () => void;
  onFavorite?: () => void;
  /** Overflow-menu content (e.g. <ItemActionMenu/>); renders the "⋯" trigger. */
  menuContent?: ReactNode;
  className?: string;
}

/** Media card — poster / episode / album / person / placeholder variants (§9). */
export function PosterCard({
  item,
  progress,
  meta,
  onClick,
  onPlay,
  onFavorite,
  menuContent,
  className,
}: PosterCardProps) {
  const aspect = ASPECT_BY_LIBRARY[item.library_id] ?? "aspect-[2/3]";
  const metaText = meta ?? (item.year ? String(item.year) : undefined);
  const posterUrl = item.poster_url;
  const playLabel = strings.itemActions.playTitle(item.title ?? item.id);

  const art = posterUrl ? (
    <img src={posterUrl} alt={item.title ?? item.id} className="h-full w-full object-cover" />
  ) : (
    <div className="flex h-full w-full flex-col items-center justify-center gap-2 bg-gradient-to-b from-surface-container-high to-surface-container">
      <WavePattern className="h-8 w-16 text-outline-variant/60" />
      <Film className="h-6 w-6 text-outline-variant/50" aria-hidden="true" />
    </div>
  );

  return (
    <div className={cn("group w-full cursor-pointer", className)}>
      <div
        className={cn(
          "relative mb-2 overflow-hidden rounded-lg border border-outline-variant/20 bg-surface-container shadow-sm transition-transform duration-200 group-hover:-translate-y-0.5",
          aspect,
        )}
      >
        {onClick ? (
          <button type="button" onClick={onClick} aria-label={playLabel} className="absolute inset-0 h-full w-full">
            {art}
          </button>
        ) : (
          art
        )}

        {/* Hover overlay — play + favorite + menu. pointer-events-none so clicks on
            the scrim fall through to the art button; the controls re-enable it. */}
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center gap-3 bg-overlay-scrim opacity-0 backdrop-blur-[2px] transition-opacity duration-150 group-hover:opacity-100 group-focus-within:opacity-100">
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
          <div className="pointer-events-auto absolute right-2 top-2 flex flex-col gap-2">
            {onFavorite && (
              <button
                type="button"
                aria-label={item.favorited ? strings.itemActions.removeFavorite : strings.itemActions.addFavorite}
                onClick={(event) => {
                  event.stopPropagation();
                  onFavorite();
                }}
                className={cn(
                  "flex h-8 w-8 items-center justify-center rounded-full bg-surface-container/50 text-on-surface backdrop-blur-md transition-colors hover:text-accent-sea-glass",
                  item.favorited && "text-accent-sea-glass",
                )}
              >
                <Heart className={cn("h-4 w-4", item.favorited && "fill-current")} />
              </button>
            )}
            {menuContent && (
              <DropdownMenu
                label={strings.itemActions.moreActions(item.title ?? item.id)}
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
        </div>

        {typeof progress === "number" && (
          <div className="absolute bottom-0 left-0 h-1 w-full bg-surface-container-highest">
            <div
              className="h-full bg-accent-sea-glass"
              style={{ width: `${Math.min(100, Math.max(0, progress * 100))}%` }}
            />
          </div>
        )}
      </div>

      <h3 className="truncate text-body-md font-medium text-on-surface">{item.title}</h3>
      {metaText && <p className="mt-0.5 text-label-md text-on-surface-variant">{metaText}</p>}
    </div>
  );
}
