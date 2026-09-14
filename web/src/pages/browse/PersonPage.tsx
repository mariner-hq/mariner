import { useNavigate, useParams, useSearch } from "@tanstack/react-router";
import { Avatar } from "@/components/ui/Avatar";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { Skeleton } from "@/components/ui/Skeleton";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { usePerson } from "@/hooks/use-people";
import { entryPosterCard, entryRoute, isTvEntry, type LibraryItemResponse } from "@/lib/library-item";
import { capitalizeName } from "@/lib/format";
import type { ViewMode } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { BrowseToolbar } from "@/components/browse/BrowseToolbar";
import { useBrowseEntries } from "@/hooks/use-browse";
import { gridIsLoading, hasFilters, mergeBrowseState } from "@/lib/browse-search";
import { filterParams, type FilterParams } from "@/lib/browse-model";
import { LibraryGrid } from "./components/LibraryGrid";

export function PersonPage() {
  const { id } = useParams({ from: "/auth-guard/shell/person/$id" });
  const search = useSearch({ from: "/auth-guard/shell/person/$id" });
  const { sort, view } = search;
  const filters = filterParams(search);
  const navigate = useNavigate();
  const { data: person, isLoading: personLoading } = usePerson(id);
  const {
    items: credits,
    total,
    hasMore,
    loadMore,
    isLoading: creditsLoading,
    isFetching,
    isError,
    refetch,
  } = useBrowseEntries({ kind: "person", id }, sort, filters);

  // The ambient backdrop echoes the first credited item with art.
  usePosterDefault(credits.map(entryPosterCard).find((item) => item.poster_url)?.poster_url ?? null);

  function navigateBrowse(next: { sort?: string; filters?: FilterParams; view?: ViewMode }) {
    const merged = mergeBrowseState({ sort, view, filters }, next);
    void navigate({
      to: "/person/$id",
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

  /** The person's role on a media credit — shows carry no per-role credit. */
  function roleFor(entry: LibraryItemResponse): string | undefined {
    if (isTvEntry(entry)) return undefined;
    return (
      entry.item.cast.find((credit) => credit.person_id === id)?.character_name ??
      entry.item.crew.find((credit) => credit.person_id === id)?.job ??
      undefined
    );
  }

  const contentLoading = gridIsLoading(credits.length, { isLoading: creditsLoading, isFetching, total });

  // The person record gates the page; the credits grid then loads in place, so
  // a filter change never tears the toolbar down mid-edit.
  if (personLoading) {
    return (
      <div className="pb-8">
        <div className="flex items-center gap-6 px-4 pt-6 md:px-6">
          <Skeleton className="h-24 w-24 rounded-full" />
          <div className="space-y-3">
            <Skeleton className="h-9 w-48" />
            <Skeleton className="h-5 w-32" />
          </div>
        </div>
        <PosterGridSkeleton count={10} className="mt-10 px-4 md:px-6" />
      </div>
    );
  }

  if (!person) {
    return <EmptyState title={strings.person.notFound} body={strings.person.notFoundBody} />;
  }

  const name = capitalizeName(person.name);

  return (
    <div className="pb-8 px-4 pt-6 md:px-6">
      <div className="mb-6 flex items-center gap-6">
        <Avatar name={name} src={person.headshot_url} size="xl" />
        <div className="min-w-0">
          <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{name}</h1>
          <p className="mt-2 text-numeral-data text-on-surface-variant">
            {strings.person.credits(total > 0 ? total : credits.length)}
          </p>
        </div>
      </div>

      <BrowseToolbar
        sort={sort}
        filters={filters}
        view={view}
        onSortChange={(next) => navigateBrowse({ sort: next })}
        onFiltersChange={(next) => navigateBrowse({ filters: next })}
        onViewChange={(next) => navigateBrowse({ view: next })}
      />

      {isError && (
        <ErrorState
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
          <PosterGridSkeleton count={10} className="mt-0" />
        ) : credits.length === 0 ? (
          <EmptyState
            title={hasFilters(filters) ? strings.person.noMatchesTitle : strings.person.noCreditsTitle}
            body={hasFilters(filters) ? strings.person.noMatchesBody : strings.person.noCreditsBody}
          />
        ) : (
          <LibraryGrid
            entries={credits}
            view={view}
            onSelect={goToEntry}
            metaForEntry={(entry) => roleFor(entry)}
          />
        ))}

      {hasMore && !contentLoading && (
        <div className="mt-8 flex justify-center">
          <LoadMoreButton loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}
    </div>
  );
}
