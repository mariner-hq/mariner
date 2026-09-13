import { useEffect, useState, type FormEvent } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { Search } from "lucide-react";
import { PosterCard } from "@/components/media/PosterCard";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { PersonCard } from "@/components/media/PersonCard";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { Button } from "@/components/ui/Button";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { EmptyState } from "@/components/ui/EmptyState";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { type MediaFilter } from "@/lib/constants";
import { useSearchResults } from "@/hooks/use-items";
import { entryId, entryPosterCard } from "@/lib/library-item";
import { strings } from "@/lib/strings";

type Filter = MediaFilter;

const FILTER_TABS: TabItem<Filter>[] = [
  { id: "all", label: strings.search.filterAll },
  { id: "movie", label: strings.search.filterMovies },
  { id: "tv", label: strings.search.filterTv },
  { id: "music", label: strings.search.filterMusic },
  { id: "people", label: strings.search.filterPeople },
];

/** Tab labels keyed by filter — used by the tab-specific empty states. */
const TAB_LABELS: Record<Filter, string> = {
  all: strings.search.filterAll,
  movie: strings.search.filterMovies,
  tv: strings.search.filterTv,
  music: strings.search.filterMusic,
  people: strings.search.filterPeople,
};

export function SearchPage() {
  const navigate = useNavigate();
  // Query + filter live in the URL (ADR-033 §2) — deep-linkable and shareable.
  // validateSearch guarantees both are always defined (tests mirror it).
  const search = useSearch({ from: "/auth-guard/shell/search" });
  const query = search.q;
  const filter: Filter = search.filter;

  // The URL query is the input value (updates per keystroke, deep-linkable);
  // the API query is debounced 300ms so rapid typing fires one request.
  // Tabs filter the single response client-side, so switching tabs never
  // touches the debounced value — the first render already initializes it.
  const trimmed = query.trim();
  const [debouncedQuery, setDebouncedQuery] = useState(trimmed);

  useEffect(() => {
    const timer = setTimeout(() => setDebouncedQuery(trimmed), 300);
    return () => clearTimeout(timer);
  }, [trimmed]);

  const { items, people, isLoading, isFetching, isError, hasMore, loadMore, data: page } =
    useSearchResults(debouncedQuery);

  // Tabs filter the single response client-side — switching never refetches.
  const visibleItems = items.filter((item) => {
    if (filter === "tv") return item.kind === "tv";
    if (filter === "movie") return item.kind === "movie";
    if (filter === "music") return item.kind === "music";
    return true;
  });

  // The ambient backdrop echoes the first result with art.
  usePosterDefault(items.map(entryPosterCard).find((item) => item.poster_url)?.poster_url ?? null);

  function onQueryChange(value: string) {
    // replace, not push: as-you-type URL sync must not pile up history entries.
    void navigate({ to: "/search", search: { q: value, filter }, replace: true });
  }

  function onFilterChange(value: Filter) {
    void navigate({ to: "/search", search: { q: query, filter: value } });
  }

  /** Empty state for a tab that has no matches while other tabs do. */
  function tabEmptyState(label: string) {
    return (
      <EmptyState
        title={strings.search.noResultsTab(label)}
        body={strings.search.noResultsTabBody}
        action={
          <Button variant="outline" onClick={() => onFilterChange("all")}>
            {strings.search.showAllResults}
          </Button>
        }
      />
    );
  }

  function onSubmit(event: FormEvent) {
    event.preventDefault();
    void navigate({ to: "/search", search: { q: query.trim(), filter } });
  }

  return (
    <div className="py-4">
      <form onSubmit={onSubmit} className="relative" role="search">
        <button
          type="submit"
          aria-label={strings.search.label}
          className="absolute left-2 top-1/2 z-10 flex h-10 w-10 -translate-y-1/2 items-center justify-center text-on-surface-variant transition-colors hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent-sea-glass"
        >
          <Search className="h-5 w-5" aria-hidden="true" />
        </button>
        <input
          type="search"
          value={query}
          onChange={(event) => onQueryChange(event.target.value)}
          placeholder={strings.search.placeholder}
          aria-label={strings.search.label}
          autoFocus
          className="w-full rounded-full border border-outline-variant bg-surface-container-high py-3.5 pl-12 pr-4 text-body-lg text-on-surface placeholder:text-on-surface-variant/60 transition-all focus:border-accent-sea-glass focus:outline-none focus:ring-1 focus:ring-accent-sea-glass"
        />
      </form>

      <div className="mt-6">
        <Tabs tabs={FILTER_TABS} value={filter} onValueChange={onFilterChange} />
      </div>

      {trimmed === "" ? (
        <EmptyState title={strings.search.promptTitle} body={strings.search.promptBody} />
      ) : isError ? (
        <EmptyState title={strings.error.generic} body={strings.search.errorBody} />
      ) : isLoading || !page ? (
        <PosterGridSkeleton heading count={8} />
      ) : filter === "people" ? (
        people.length === 0 ? (
          items.length === 0 ? (
            <EmptyState title={strings.search.noResults} body={strings.search.noResultsBody} />
          ) : (
            tabEmptyState(TAB_LABELS.people)
          )
        ) : (
          <div className="mt-8 space-y-6">
            <h2 className="text-headline-md font-headline-md text-on-surface">
              {strings.search.results(debouncedQuery)}
            </h2>
            <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
              {people.map((person) => (
                <PersonCard
                  key={person.id}
                  person={person}
                  onClick={() => void navigate({ to: "/person/$id", params: { id: person.id } })}
                />
              ))}
            </div>
          </div>
        )
      ) : visibleItems.length === 0 ? (
        items.length === 0 ? (
          people.length === 0 ? (
            <EmptyState title={strings.search.noResults} body={strings.search.noResultsBody} />
          ) : (
            <EmptyState
              title={strings.search.noMediaFound}
              body={strings.search.noMediaFoundBody(people.length)}
              action={
                <Button variant="outline" onClick={() => onFilterChange("people")}>
                  {strings.search.viewPeople}
                </Button>
              }
            />
          )
        ) : hasMore ? (
          // The combined list is still paginating — a tab with no matches on
          // the loaded page may still have them on later pages, so the state
          // must not claim a definitive "no results" (and keep load-more).
          <EmptyState
            title={strings.search.noResultsTabYet(TAB_LABELS[filter])}
            body={strings.search.noResultsTabYetBody}
            action={
              <LoadMoreButton loading={isFetching} onLoadMore={loadMore} />
            }
          />
        ) : (
          tabEmptyState(TAB_LABELS[filter])
        )
      ) : (
        <div className="mt-8 space-y-6">
          <h2 className="text-headline-md font-headline-md text-on-surface">
            {strings.search.results(debouncedQuery)}
          </h2>
          <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
            {visibleItems.map((entry) => (
              <PosterCard
                key={entryId(entry)}
                item={entryPosterCard(entry)}
                onClick={() => {
                  if (entry.kind === "tv") {
                    void navigate({ to: "/show/$id", params: { id: entry.show.id } });
                  } else {
                    void navigate({ to: "/item/$id", params: { id: entry.item.id } });
                  }
                }}
              />
            ))}
          </div>
          {hasMore && (
            <div className="flex justify-center">
              <LoadMoreButton loading={isFetching} onLoadMore={loadMore} />
            </div>
          )}
        </div>
      )}
    </div>
  );
}
