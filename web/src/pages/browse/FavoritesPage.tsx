import { useNavigate, useSearch } from "@tanstack/react-router";
import { PosterCard } from "@/components/media/PosterCard";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { useEpisodePoster } from "@/hooks/use-episode-poster";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Button } from "@/components/ui/Button";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { BrowseToolbar } from "@/components/browse/BrowseToolbar";
import { useBrowseFavorites } from "@/hooks/use-browse";
import { gridIsLoading, hasFilters, mergeBrowseState } from "@/lib/browse-search";
import { filterParams, type FilterParams } from "@/lib/browse-model";
import { POSTER_ASPECTS, type ViewMode } from "@/lib/constants";
import { strings } from "@/lib/strings";

/** Favorites/watchlist — the user's marked items, server-sorted and filtered. */
export function FavoritesPage() {
  const navigate = useNavigate();
  const search = useSearch({ from: "/auth-guard/shell/favorites" });
  const { sort, view } = search;
  const filters = filterParams(search);
  const { items, total, hasMore, loadMore, isLoading, isPending, isFetching, isError, refetch } =
    useBrowseFavorites(sort, filters);

  // The ambient backdrop echoes a favorited item's art. Episodes rarely carry
  // their own poster, so when the whole list lacks one the wash resolves the
  // FIRST item through the same own → season → show chain the cards use (its
  // queries are shared with the cards' own resolution — zero extra fetches)
  // instead of vanishing on an episode-heavy favorites list.
  const ownPosterItem = items.find((item) => item.poster_url);
  const chainSource = ownPosterItem ? null : (items[0] ?? null);
  const chainPoster = useEpisodePoster(chainSource ?? { poster_url: null, season_id: null });
  usePosterDefault(ownPosterItem?.poster_url ?? chainPoster ?? null);

  function navigateBrowse(next: { sort?: string; filters?: FilterParams; view?: ViewMode }) {
    const merged = mergeBrowseState({ sort, view, filters }, next);
    void navigate({
      to: "/favorites",
      search: {
        sort: merged.sort,
        view: merged.view,
        ...merged.filters,
      },
    });
  }

  const contentLoading = gridIsLoading(items.length, { isLoading, isFetching, total });

  // The first load owns the page; a later reload (a filter change) loads in
  // place so an open filter popover is never torn down.
  if (isPending && items.length === 0) {
    return (
      <div className="py-4">
        <div className="mb-8 border-b border-outline-variant/30 pb-4">
          <div className="h-10 w-48 animate-pulse rounded bg-surface-container-high" />
          <div className="mt-2 h-5 w-24 animate-pulse rounded bg-surface-container-high" />
        </div>
        <PosterGridSkeleton count={10} className="mt-0" />
      </div>
    );
  }

  if (items.length === 0 && !hasFilters(filters)) {
    return (
      <EmptyState
        title={strings.favorites.emptyTitle}
        body={strings.favorites.emptyBody}
        action={
          <Button variant="accent" onClick={() => void navigate({ to: "/library", search: { library: "", sort: "added_desc", view: "grid" } })}>
            {strings.favorites.emptyAction}
          </Button>
        }
      />
    );
  }

  return (
    <div className="py-4">
      {/* Favorites renders one layout (a poster grid of flat items), so it
          shares the toolbar without the view switcher. */}
      <BrowseToolbar
        heading={
          <div>
            <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">
              {strings.favorites.title}
            </h1>
            <p className="mt-2 text-numeral-data text-on-surface-variant">
              {strings.library.items(total > 0 ? total : items.length)}
            </p>
          </div>
        }
        sort={sort}
        filters={filters}
        onSortChange={(next) => navigateBrowse({ sort: next })}
        onFiltersChange={(next) => navigateBrowse({ filters: next })}
      />
      {isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : contentLoading ? (
        <PosterGridSkeleton count={10} className="mt-0" />
      ) : items.length === 0 ? (
        <EmptyState title={strings.favorites.noMatchesTitle} body={strings.favorites.noMatchesBody} />
      ) : (
        <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
          {items.map((item) => (
            <PosterCard
              key={item.id}
              item={item}
              // Favorites is a poster grid that mixes movies and TV episodes —
              // force every card to the movie 2:3 portrait so episodes don't
              // read as wide 16:9 cards next to portraits (ADR-066 grid design).
              aspect={POSTER_ASPECTS.movie}
              onClick={() => void navigate({ to: "/item/$id", params: { id: item.id } })}
            />
          ))}
        </div>
      )}
      {hasMore && !contentLoading && (
        <div className="mt-8 flex justify-center">
          <LoadMoreButton loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}
    </div>
  );
}
