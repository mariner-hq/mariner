import { listingNavigation, useListingVisit } from "@/hooks/use-listing-visit";
import { useNavigate, useParams, useSearch } from "@tanstack/react-router";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { useGenre } from "@/hooks/use-genres";
import { entryPosterCard, entryRoute, type LibraryItemResponse } from "@/lib/library-item";
import { genreLabel } from "@/lib/format";
import type { ViewMode } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { BrowseToolbar } from "@/components/browse/BrowseToolbar";
import { useBrowseEntries } from "@/hooks/use-browse";
import { gridIsLoading, hasFilters, mergeBrowseState } from "@/lib/browse-search";
import { filterParams, type FilterParams } from "@/lib/browse-model";
import { LibraryGrid } from "./components/LibraryGrid";

export function GenrePage() {
  const { id } = useParams({ from: "/auth-guard/shell/genre/$id" });
  const visit = useListingVisit();
  const search = useSearch({ from: "/auth-guard/shell/genre/$id" });
  const { sort, view } = search;
  const filters = filterParams(search);
  const navigate = useNavigate();
  const { data: genre, isLoading: genreLoading } = useGenre(id);
  const { items, total, showFooter, loadMore, recovery, isLoading, isFetching, isError, refetch } =
    useBrowseEntries({ kind: "genre", id }, sort, filters, visit);

  // Ambient backdrop echoes the first tagged item with art (never blank while any poster exists).
  usePosterDefault(items.map(entryPosterCard).find((item) => item.poster_url)?.poster_url ?? null);

  function navigateBrowse(next: { sort?: string; filters?: FilterParams; view?: ViewMode }) {
    const merged = mergeBrowseState({ sort, view, filters }, next);
    void navigate({
      state: listingNavigation(visit, next),
      to: "/genre/$id",
      params: { id }, search: {
        sort: merged.sort,
        view: merged.view,
        ...merged.filters,
      },
    });
  }

  function goToEntry(entry: LibraryItemResponse) {
    const route = entryRoute(entry);
    void navigate({ to: route.to, params: { id: route.id } });
  }

  const contentLoading = gridIsLoading(items.length, { isLoading, isFetching, total });

  // Only the genre record itself replaces the page; a filtering grid reload stays
  // inside the content area, so the toolbar (and any open filter popover) survives.
  if (genreLoading) {
    return (
      <div className="pb-8">
        <header className="px-4 pt-6 md:px-6">
          <div className="h-10 w-56 animate-pulse rounded bg-surface-container-high" />
          <div className="mt-2 h-5 w-24 animate-pulse rounded bg-surface-container-high" />
        </header>
        <PosterGridSkeleton count={10} className="mt-10 px-4 md:px-6" />
      </div>
    );
  }

  if (!genre) {
    return <EmptyState title={strings.genre.notFound} body={strings.genre.notFoundBody} />;
  }

  return (
    <div className="pb-8 px-4 pt-6 md:px-6">
      <BrowseToolbar
        heading={
          <div>
            <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">
              {genreLabel(genre.key, genre.name)}
            </h1>
            <p className="mt-2 text-numeral-data text-on-surface-variant">
              {strings.genre.items(total > 0 ? total : items.length)}
            </p>
          </div>
        }
        sort={sort}
        filters={filters}
        view={view}
        onSortChange={(next) => navigateBrowse({ sort: next })}
        onFiltersChange={(next) => navigateBrowse({ filters: next })}
        onViewChange={(next) => navigateBrowse({ view: next })}
      />

      {isError && (
        <ErrorState
          className="mt-6"
          title={strings.error.generic}
          action={
            <Button variant="outline" size="sm" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      )}

      {!isError &&
        (contentLoading ? (
          <PosterGridSkeleton count={10} className="mt-6" />
        ) : items.length === 0 ? (
          <EmptyState
            className="mt-6"
            title={hasFilters(filters) ? strings.genre.noMatchesTitle : strings.genre.noItemsTitle}
            body={hasFilters(filters) ? strings.genre.noMatchesBody : strings.genre.noItemsBody}
          />
        ) : (
          <div className="mt-6">
            <LibraryGrid entries={items} view={view} onSelect={goToEntry} />
          </div>
        ))}

      {showFooter && !contentLoading && (
        <div className="mt-8 flex justify-center">
          <LoadMoreButton recovery={recovery} loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}
    </div>
  );
}
