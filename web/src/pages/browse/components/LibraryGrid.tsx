import type { ReactNode } from "react";
import { PosterCard } from "@/components/media/PosterCard";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { ArtImage } from "@/components/ui/ArtImage";
import { EmptyState } from "@/components/ui/EmptyState";
import type { components } from "@/types/api";
import { strings } from "@/lib/strings";

type ItemResponse = components["schemas"]["ItemResponse"];
type ShowResponse = components["schemas"]["ShowResponse"];

export type LibraryEntry = ItemResponse | ShowResponse;

export interface LibraryGridProps {
  entries: LibraryEntry[];
  view: "grid" | "list";
  progressMap?: Record<string, number>;
  onSelect: (id: string) => void;
  /** Hover play affordance — shows open their detail page instead. */
  onPlay?: (item: ItemResponse) => void;
  onFavorite?: (item: ItemResponse) => void;
  /** Overflow-menu content — movies and shows both get one (e.g. add to
   *  collection); the caller decides what the entry kind may do. */
  menuContent?: (entry: LibraryEntry) => ReactNode;
  /** Empty-state CTA — the page owns what it does (e.g. start a scan). */
  emptyAction?: ReactNode;
}

function isShow(entry: LibraryEntry): entry is ShowResponse {
  return "episode_count" in entry;
}

export function LibraryGrid({
  entries,
  view,
  progressMap,
  onSelect,
  onPlay,
  onFavorite,
  menuContent,
  emptyAction,
}: LibraryGridProps) {
  if (entries.length === 0) {
    return (
      <EmptyState
        className="min-h-0"
        title={strings.library.emptyTitle}
        body={strings.library.emptyBody}
        action={emptyAction}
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
            menuContent={!menuContent ? undefined : menuContent(entry)}
          />
        );
      })}
    </div>
  );
}
