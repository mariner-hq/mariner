import type { ReactNode } from "react";
import { PosterCard } from "@/components/media/poster-card";
import { MissingArtwork } from "@/components/media/missing-artwork";
import { ArtImage } from "@/components/ui/art-image";
import { EmptyState } from "@/components/ui/empty-state";
import { Button } from "@/components/ui/button";
import type { components } from "@/types/api";
import { strings } from "@/lib/strings";

type ItemResponse = components["schemas"]["ItemResponse"];
type ShowResponse = components["schemas"]["ShowResponse"];

/** One grid cell source — a library item (movie/music) or a TV show. */
export type LibraryEntry = ItemResponse | ShowResponse;

export interface LibraryGridProps {
  entries: LibraryEntry[];
  view: "grid" | "list";
  /** Watched-progress fraction per entry id (movies only). */
  progressMap?: Record<string, number>;
  onSelect: (id: string) => void;
  /** Hover play affordance — movies only; shows open their detail page. */
  onPlay?: (item: ItemResponse) => void;
  /** Corner favorite — movies only. */
  onFavorite?: (item: ItemResponse) => void;
  /** Overflow-menu content — movies only. */
  menuContent?: (item: ItemResponse) => ReactNode;
}

function isShow(entry: LibraryEntry): entry is ShowResponse {
  return "episode_count" in entry;
}

/** The single library grid — one card design for every media type. Movies get
 *  the play/favorite/menu affordances; TV shows render the same card (poster,
 *  title, episode-count meta) with plain click-to-detail. */
export function LibraryGrid({
  entries,
  view,
  progressMap,
  onSelect,
  onPlay,
  onFavorite,
  menuContent,
}: LibraryGridProps) {
  if (entries.length === 0) {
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
        {entries.map((entry) => {
          const show = isShow(entry);
          return (
            <li key={entry.id}>
              <button
                type="button"
                onClick={() => onSelect(entry.id)}
                className="flex w-full items-center gap-4 rounded-lg px-2 py-3 text-left transition-colors hover:bg-surface-container"
              >
                <ArtImage
                  src={entry.poster_url}
                  alt={entry.title ?? ""}
                  fallback={
                    <MissingArtwork className="h-20 w-14 shrink-0 rounded-md border border-outline-variant/20" />
                  }
                  className="h-20 w-14 shrink-0 rounded-md border border-outline-variant/20 bg-surface-container object-cover"
                />
                <div className="min-w-0 flex-1">
                  <p className="truncate font-medium text-on-surface">{entry.title}</p>
                  <p className="mt-0.5 text-label-md text-on-surface-variant">
                    {show
                      ? strings.detail.episodes(entry.episode_count)
                      : [entry.year, entry.runtime ? strings.detail.runtime(entry.runtime) : null]
                          .filter(Boolean)
                          .join(" · ")}
                  </p>
                </div>
              </button>
            </li>
          );
        })}
      </ul>
    );
  }

  return (
    <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
      {entries.map((entry) => {
        const show = isShow(entry);
        return (
          <PosterCard
            key={entry.id}
            item={entry}
            meta={show ? strings.detail.episodes(entry.episode_count) : undefined}
            progress={progressMap?.[entry.id]}
            onClick={() => onSelect(entry.id)}
            onPlay={show || !onPlay ? undefined : () => onPlay(entry)}
            onFavorite={show || !onFavorite ? undefined : () => onFavorite(entry)}
            menuContent={show || !menuContent ? undefined : menuContent(entry)}
          />
        );
      })}
    </div>
  );
}
