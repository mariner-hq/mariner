import type { ReactNode } from "react";
import { PosterCard } from "@/components/media/PosterCard";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { ArtImage } from "@/components/ui/ArtImage";
import { EmptyState } from "@/components/ui/EmptyState";
import {
  entryId,
  entryPosterCard,
  isTvEntry,
  tvEpisodeCount,
  type LibraryItemResponse,
} from "@/lib/library-item";
import type { ViewMode } from "@/lib/constants";
import type { components } from "@/types/api";
import { strings } from "@/lib/strings";

type ItemResponse = components["schemas"]["ItemResponse"];

export type LibraryEntry = LibraryItemResponse;

export interface LibraryGridProps {
  entries: LibraryEntry[];
  view: ViewMode;
  progressMap?: Record<string, number>;
  onSelect: (entry: LibraryEntry) => void;
  /** Hover play affordance — shows open their detail page instead. */
  onPlay?: (item: ItemResponse) => void;
  onFavorite?: (item: ItemResponse) => void;
  /** Overflow-menu content — movies and shows both get one (e.g. add to
   *  collection); the caller decides what the entry kind may do. */
  menuContent?: (entry: LibraryEntry) => ReactNode;
  /** Per-entry meta line override (e.g. a person's role on their credits
   *  page). Defaults to the entry's derived meta line (episode count). */
  metaForEntry?: (entry: LibraryEntry) => string | undefined;
  /** A corner action rendered over each card in grid view (e.g. the
   *  collection grid's remove button). Omitted in list view. */
  overlayAction?: (entry: LibraryEntry) => ReactNode;
  /** Empty-state CTA — the page owns what it does (e.g. start a scan). */
  emptyAction?: ReactNode;
}

export function LibraryGrid({
  entries,
  view,
  progressMap,
  onSelect,
  onPlay,
  onFavorite,
  menuContent,
  metaForEntry,
  overlayAction,
  emptyAction,
}: LibraryGridProps) {
  if (entries.length === 0) {
    return (
      <EmptyState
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
          const show = isTvEntry(entry);
          const poster = entryPosterCard(entry);
          const item = show ? null : entry.item;
          const episodeCount = show ? tvEpisodeCount(entry) : 0;
          const mediaMeta = [
            item?.year,
            item?.runtime ? strings.detail.runtime(item.runtime) : null,
          ]
            .filter(Boolean)
            .join(" · ");
          const metaLine =
            metaForEntry?.(entry) ?? (show ? strings.detail.episodes(episodeCount) : mediaMeta);
          return (
            <li key={entryId(entry)}>
              <button
                type="button"
                onClick={() => onSelect(entry)}
                className="flex w-full items-center gap-4 rounded-lg px-2 py-3 text-left transition-colors hover:bg-surface-container"
              >
                <ArtImage
                  src={poster.poster_url}
                  alt={poster.title ?? ""}
                  fallback={
                    <MissingArtwork className="h-20 w-14 shrink-0 rounded-md border border-outline-variant/20" />
                  }
                  className="h-20 w-14 shrink-0 rounded-md border border-outline-variant/20 bg-surface-container object-cover"
                />
                <div className="min-w-0 flex-1">
                  <p className="truncate font-medium text-on-surface">{poster.title}</p>
                  <p className="mt-0.5 text-label-md text-on-surface-variant">{metaLine}</p>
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
        const show = isTvEntry(entry);
        const item = show ? null : entry.item;
        const episodeCount = show ? tvEpisodeCount(entry) : 0;
        const meta = metaForEntry?.(entry) ?? (show ? strings.detail.episodes(episodeCount) : undefined);
        const card = (
          <PosterCard
            item={entryPosterCard(entry)}
            meta={meta}
            progress={progressMap?.[entryId(entry)]}
            onClick={() => onSelect(entry)}
            onPlay={!show && onPlay && item ? () => onPlay(item) : undefined}
            onFavorite={!show && onFavorite && item ? () => onFavorite(item) : undefined}
            menuContent={!menuContent ? undefined : menuContent(entry)}
          />
        );
        if (!overlayAction) {
          return <div key={entryId(entry)}>{card}</div>;
        }
        return (
          <div key={entryId(entry)} className="relative">
            <div className="absolute -right-2 -top-2 z-20">{overlayAction(entry)}</div>
            {card}
          </div>
        );
      })}
    </div>
  );
}
