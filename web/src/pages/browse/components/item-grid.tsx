import { PosterCard } from "@/components/media/poster-card";
import { ItemActionMenu } from "@/components/media/item-action-menu";
import { MissingArtwork } from "@/components/media/missing-artwork";
import { ArtImage } from "@/components/ui/art-image";
import { Badge } from "@/components/ui/badge";
import { EmptyState } from "@/components/ui/empty-state";
import { Button } from "@/components/ui/button";
import type { components } from "@/types/api";
import { strings } from "@/lib/strings";

type ItemResponse = components["schemas"]["ItemResponse"];

interface ItemGridProps {
  items: ItemResponse[];
  /** Watched-progress fraction per item id. */
  progressMap: Record<string, number> | undefined;
  view: "grid" | "list";
  onSelect: (id: string) => void;
  onPlay: (id: string) => void;
  onAddToPlaylist: () => void;
  onDownload: (item: ItemResponse) => void;
}

/** Movie/music item grid — poster cards in grid view, compact rows in list view. */
export function ItemGrid({ items, progressMap, view, onSelect, onPlay, onAddToPlaylist, onDownload }: ItemGridProps) {
  if (items.length === 0) {
    return (
      <EmptyState
        title={strings.library.emptyTitle}
        body={strings.library.emptyBody}
        action={<Button variant="accent">{strings.library.emptyAction}</Button>}
      />
    );
  }

  if (view === "list") {
    return (
      <ul className="divide-y divide-outline-variant/20">
        {items.map((item) => (
          <li key={item.id}>
            <button
              type="button"
              onClick={() => onSelect(item.id)}
              className="flex w-full items-center gap-4 rounded-lg px-2 py-3 text-left transition-colors hover:bg-surface-container"
            >
              <ArtImage
                src={item.poster_url}
                alt=""
                fallback={<MissingArtwork className="h-20 w-14 shrink-0 rounded-md border border-outline-variant/20" />}
                className="h-20 w-14 shrink-0 rounded-md border border-outline-variant/20 bg-surface-container object-cover"
              />
              <div className="min-w-0 flex-1">
                <p className="truncate font-medium text-on-surface">{item.title}</p>
                <p className="mt-0.5 text-label-md text-on-surface-variant">
                  {[item.year, item.runtime ? strings.detail.runtime(item.runtime) : null]
                    .filter(Boolean)
                    .join(" · ")}
                </p>
              </div>
              <div className="hidden gap-2 sm:flex">
                {item.genres.slice(0, 2).map((genre) => (
                  <Badge key={genre.id} variant="muted">
                    {genre.name}
                  </Badge>
                ))}
              </div>
            </button>
          </li>
        ))}
      </ul>
    );
  }

  return (
    <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
      {items.map((item) => (
        <PosterCard
          key={item.id}
          item={item}
          progress={progressMap?.[item.id]}
          onClick={() => onSelect(item.id)}
          onPlay={() => onPlay(item.id)}
          menuContent={
            <ItemActionMenu
              item={item}
              onPlay={() => onPlay(item.id)}
              onAddToPlaylist={onAddToPlaylist}
              onDownload={() => onDownload(item)}
            />
          }
        />
      ))}
    </div>
  );
}
