import { Film } from "lucide-react";
import { ArtImage } from "@/components/ui/art-image";
import { EmptyState } from "@/components/ui/empty-state";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import type { components } from "@/types/api";
import { strings } from "@/lib/strings";

type ShowResponse = components["schemas"]["ShowResponse"];

interface ShowGridProps {
  shows: ShowResponse[];
  isLoading: boolean;
  view: "grid" | "list";
  onSelect: (id: string) => void;
}

/** TV show grid — grouped by show with poster or Film fallback. */
export function ShowGrid({ shows, isLoading, view, onSelect }: ShowGridProps) {
  if (isLoading) {
    return (
      <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
        {Array.from({ length: 6 }, (_, i) => (
          <Skeleton key={i} className="aspect-[2/3] w-full" />
        ))}
      </div>
    );
  }

  if (shows.length === 0) {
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
        {shows.map((show) => (
          <li key={show.id}>
            <button
              type="button"
              onClick={() => onSelect(show.id)}
              className="flex w-full items-center gap-4 rounded-lg px-2 py-3 text-left transition-colors hover:bg-surface-container"
            >
              {show.poster_url ? (
                <ArtImage src={show.poster_url} alt={show.title} className="h-14 w-10 shrink-0 rounded-md object-cover" />
              ) : (
                <div className="flex h-14 w-10 shrink-0 items-center justify-center rounded-md bg-surface-container">
                  <Film className="h-5 w-5 text-outline-variant/50" aria-hidden="true" />
                </div>
              )}
              <div className="min-w-0 flex-1">
                <p className="truncate font-medium text-on-surface">{show.title}</p>
                <p className="mt-0.5 text-label-md text-on-surface-variant">
                  {strings.detail.episodes(show.episode_count)}
                </p>
              </div>
            </button>
          </li>
        ))}
      </ul>
    );
  }

  return (
    <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
      {shows.map((show) => (
        <button
          key={show.id}
          type="button"
          onClick={() => onSelect(show.id)}
          className="group flex flex-col rounded-xl border border-outline-variant/20 bg-surface-container-high p-4 text-left transition-colors hover:bg-surface-container-highest"
        >
          {show.poster_url ? (
            <ArtImage src={show.poster_url} alt={show.title} className="mb-3 aspect-[2/3] w-full rounded-lg object-cover" />
          ) : (
            <div className="mb-3 flex aspect-[2/3] w-full items-center justify-center rounded-lg bg-gradient-to-b from-surface-container-high to-surface-container">
              <Film className="h-10 w-10 text-outline-variant/40" aria-hidden="true" />
            </div>
          )}
          <p className="truncate text-body-md font-medium text-on-surface">{show.title}</p>
          <p className="mt-1 text-label-md text-on-surface-variant">
            {strings.detail.episodes(show.episode_count)}
          </p>
        </button>
      ))}
    </div>
  );
}
