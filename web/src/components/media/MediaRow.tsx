import type { components } from "@/types/api";
import { ContinueWatchingCard } from "@/components/media/ContinueWatchingCard";
import { PosterCard, type PosterCardData } from "@/components/media/PosterCard";
import { entryId, entryItem, entryPosterCard, isTvEntry, type LibraryItemResponse } from "@/lib/library-item";
import { cn } from "@/lib/utils";

type ItemResponse = components["schemas"]["ItemResponse"];

/** What a row card can be: a playable `ItemResponse` (continue-watching, movie/
 *  music rows) or a tagged home `LibraryItemResponse` (which may be a whole TV
 *  show — home's recently-added row features shows, never episodes). */
export type MediaRowItem = ItemResponse | LibraryItemResponse;

/** Narrow a row item to the tagged browse entry — the `kind` discriminator
 *  (`ItemResponse` never carries `kind`), never field sniffing (ADR-066). */
function isLibraryEntry(item: MediaRowItem): item is LibraryItemResponse {
  return "kind" in item;
}

export interface MediaRowProps {
  title: string;
  items: MediaRowItem[];
  /** Per-item watched fraction keyed by item id (continue-watching only). */
  progress?: Record<string, number>;
  /** Whole-card selection: receives the entry id and whether it is a whole TV
   *  show (so the caller can route to /show vs /item). */
  onSelect?: (id: string, isShow: boolean) => void;
  /** Optional play action — renders the hover play button on each card. Only
   *  meaningful for playable items; hidden for whole-show entries. */
  onPlay?: (id: string) => void;
  variant?: "poster" | "wide";
  /** Force one poster aspect on every card (e.g. a mixed movie/episode rail
   *  that wants a uniform 2:3 look — favorites). Passed straight to PosterCard. */
  aspect?: string;
  className?: string;
}

/** Horizontal scroll strip with edge fade (design-system.md §5/§11). */
export function MediaRow({
  title,
  items,
  progress,
  onSelect,
  onPlay,
  variant = "poster",
  aspect,
  className,
}: MediaRowProps) {
  // The wide (continue-watching) variant is file-level only — every item is a
  // playable media item, never a whole-show tag. Narrow through the guard so
  // a stray tagged entry is dropped instead of type-asserted into an
  // `ItemResponse` (ADR-066).
  if (variant === "wide") {
    const playable = items.filter((item): item is ItemResponse => !isLibraryEntry(item));
    return (
      <section className={cn("space-y-3", className)}>
        <h2 className="text-label-md uppercase tracking-widest text-on-surface-variant">{title}</h2>
        <div className="relative">
          <div className="scrollbar-hidden -mx-1 flex snap-x gap-4 overflow-x-auto px-1 pb-2">
            {playable.map((item) => (
              <div key={item.id} className="w-72 shrink-0 snap-start sm:w-96">
                <ContinueWatchingCard
                  item={item}
                  progress={progress?.[item.id]}
                  onClick={onSelect ? () => onSelect(item.id, false) : undefined}
                  onPlay={onPlay ? () => onPlay(item.id) : undefined}
                />
              </div>
            ))}
          </div>
          <div className="pointer-events-none absolute inset-y-0 left-0 w-6 bg-linear-to-r from-background to-transparent" />
          <div className="pointer-events-none absolute inset-y-0 right-0 w-6 bg-linear-to-l from-background to-transparent" />
        </div>
      </section>
    );
  }

  return (
    <section className={cn("space-y-3", className)}>
      <h2 className="text-label-md uppercase tracking-widest text-on-surface-variant">{title}</h2>
      <div className="relative">
        <div className="scrollbar-hidden -mx-1 flex snap-x gap-4 overflow-x-auto px-1 pb-2">
          {items.map((item) => {
            // Normalize a tagged entry (movie/music → its own item, tv → the
            // show) or a raw playable item onto the poster-card surface.
            const isTagged = isLibraryEntry(item);
            const card: PosterCardData = isTagged ? entryPosterCard(item) : item;
            const id = isTagged ? entryId(item) : item.id;
            const isShow = isTagged && isTvEntry(item);
            const playable = isTagged && !isShow ? entryItem(item) : null;
            const playId = isTagged ? (isShow ? null : (playable?.id ?? id)) : id;
            return (
              <div key={id} className="w-36 shrink-0 snap-start sm:w-40">
                <PosterCard
                  item={card}
                  aspect={aspect}
                  progress={progress?.[id]}
                  onClick={onSelect ? () => onSelect(id, isShow) : undefined}
                  onPlay={onPlay && playId ? () => onPlay(playId) : undefined}
                />
              </div>
            );
          })}
        </div>
        <div className="pointer-events-none absolute inset-y-0 left-0 w-6 bg-linear-to-r from-background to-transparent" />
        <div className="pointer-events-none absolute inset-y-0 right-0 w-6 bg-linear-to-l from-background to-transparent" />
      </div>
    </section>
  );
}
