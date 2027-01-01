import { DEFAULT_BROWSE_SEARCH } from "@/lib/browse-search";
import { useCallback, useMemo, useRef, type FormEvent } from "react";
import { useListingVisit } from "@/hooks/use-listing-visit";
import { useNavigate, useRouter, useSearch, useCanGoBack } from "@tanstack/react-router";
import { Search } from "lucide-react";
import { PosterCard } from "@/components/media/PosterCard";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { PersonCard } from "@/components/media/PersonCard";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { useModalFocus } from "@/hooks/use-modal-focus";
import { useDebouncedValue } from "@/hooks/use-debounced-value";
import { Button } from "@/components/ui/Button";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { EmptyState } from "@/components/ui/EmptyState";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { type MediaFilter } from "@/lib/constants";
import { useSearchResults } from "@/hooks/use-items";
import { entryId, entryPosterCard, type LibraryItemResponse } from "@/lib/library-item";
import { strings } from "@/lib/strings";
import { surfaces } from "@/lib/surfaces";

type Filter = MediaFilter;

const FILTER_TABS: TabItem<Filter>[] = [
  { id: "all", label: strings.search.filterAll },
  { id: "movie", label: strings.search.filterMovies },
  { id: "tv", label: strings.search.filterTv },
  ...(surfaces.music ? [{ id: "music" as const, label: strings.search.filterMusic }] : []),
  { id: "people", label: strings.search.filterPeople },
];

const TAB_LABELS: Record<Filter, string> = {
  all: strings.search.filterAll,
  movie: strings.search.filterMovies,
  tv: strings.search.filterTv,
  music: strings.search.filterMusic,
  people: strings.search.filterPeople,
};

export function SearchPage() {
  const navigate = useNavigate();
  const router = useRouter();
  const canGoBack = useCanGoBack();
  const panelRef = useRef<HTMLDivElement>(null);
  // Query + filter live in the URL (deep-linkable); validateSearch guarantees both.
  const search = useSearch({ from: "/auth-guard/shell/search" });
  const query = search.q;
  const filter: Filter = !surfaces.music && search.filter === "music" ? "all" : search.filter;

  /** Close by returning to the opener: in-palette changes replace history, so
   *  one step back is always the opener; a deep-linked palette closes home. */
  const close = useCallback(() => {
    if (canGoBack) {
      router.history.back();
      return;
    }
    void navigate({ to: "/", replace: true });
  }, [canGoBack, navigate, router]);

  // Focus moves into the palette, Tab is trapped, Escape closes, body scroll locks.
  useModalFocus(true, panelRef, close);

  // The URL query is the input value (updates per keystroke, deep-linkable); the
  // API query is debounced 300ms so rapid typing fires one request.
  const trimmed = query.trim();
  const visit = useListingVisit();
  const pending = useMemo(() => ({ trimmed, visit }), [trimmed, visit]);
  const { trimmed: debouncedQuery, visit: settledVisit } = useDebouncedValue(pending);
  const visible = useCallback((entry: LibraryItemResponse) =>
    (surfaces.music || entry.kind !== "music") && (filter === "all" || entry.kind === filter),
  [filter]);

  const { items: results, people, suggestion, isLoading, isFetching, isError, refetch, showFooter, loadMore, recovery, data: page } =
    useSearchResults(debouncedQuery, visible, settledVisit);
  const items = results.filter((item) => surfaces.music || item.kind !== "music");

  // Tabs filter the single response client-side — switching never refetches.
  const visibleItems = items.filter((item) => {
    if (filter === "tv") return item.kind === "tv";
    if (filter === "movie") return item.kind === "movie";
    if (filter === "music") return item.kind === "music";
    return true;
  });

  // The ambient backdrop echoes the first result with art.
  usePosterDefault(items.map(entryPosterCard).find((item) => item.poster_url)?.poster_url ?? null);

  // `usePaginatedQuery` keeps the previous page while the next request runs, so
  // the suggestion and count must track the settled query only.
  const metaReady = trimmed !== "" && trimmed === debouncedQuery && !isFetching && !isError;
  const announcedCount = filter === "people" ? people.length : visibleItems.length;

  function onQueryChange(value: string) {
    // replace, not push: as-you-type URL sync must not pile up history entries.
    void navigate({ to: "/search", search: { q: value, filter }, replace: true });
  }

  function onFilterChange(value: Filter) {
    // replace too: a tab is a filter on the palette, not a page visit — pushing
    // one entry per tab made an outside click only pop the last tab.
    void navigate({ to: "/search", search: { q: query, filter: value }, state: { listingVisit: visit }, replace: true });
  }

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
    // replace: submitting pins the query, it is not a new page in the stack.
    void navigate({ to: "/search", search: { q: query.trim(), filter }, state: { listingVisit: visit }, replace: true });
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-overlay-scrim p-4 pt-[10vh] backdrop-blur-xl"
      role="dialog"
      aria-modal="true"
      aria-label={strings.search.label}
    >
      {/* Backdrop — a full-panel button so click-to-close is keyboard-reachable. */}
      <button
        type="button"
        aria-label={strings.common.close}
        onClick={close}
        className="absolute inset-0 cursor-default"
      />
      <div
        ref={panelRef}
        tabIndex={-1}
        className="search-palette relative flex max-h-[80vh] w-full max-w-5xl flex-col overflow-hidden rounded-2xl border chrome-border bg-surface shadow-2xl focus:outline-none"
      >
        <div className="border-b chrome-border p-5 md:px-8 md:pt-7">
          <form onSubmit={onSubmit} className="relative" role="search">
            <button
              type="submit"
              aria-label={strings.search.label}
              className="absolute start-2 top-1/2 z-10 flex h-10 w-10 -translate-y-1/2 items-center justify-center text-on-surface-variant transition-colors hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent-sea-glass"
            >
              <Search className="h-5 w-5" aria-hidden="true" />
            </button>
            <input
              type="search"
              value={query}
              onChange={(event) => onQueryChange(event.target.value)}
              placeholder={strings.search.placeholder}
              aria-label={strings.search.label}
              // eslint-disable-next-line jsx-a11y/no-autofocus -- the search page exists to type a query
              autoFocus
              className="w-full rounded-lg bg-transparent py-3 ps-14 pe-4 text-headline-md font-semibold tracking-tight text-on-surface placeholder:text-on-surface-variant focus:outline-none focus-visible:ring-2 focus-visible:ring-accent-sea-glass"
            />
          </form>

          <div className="mt-4">
            <Tabs tabs={FILTER_TABS} value={filter} onValueChange={onFilterChange} className="border-b-0" />
          </div>
        </div>

        <div key={`${debouncedQuery}:${filter}`} data-scroll-restoration-id="search-results" className="overflow-y-auto p-5 md:p-8">
          {metaReady && suggestion && (
            <p className="mb-3 text-body-md text-on-surface-variant">
              {strings.search.didYouMean}{" "}
              <button
                type="button"
                onClick={() => onQueryChange(suggestion)}
                className="font-medium text-accent-sea-glass underline underline-offset-2"
              >
                {suggestion}
              </button>
            </p>
          )}
          {metaReady && (
            <span role="status" aria-live="polite" className="sr-only">
              {strings.search.resultCount(announcedCount)}
            </span>
          )}
          {trimmed === "" ? (
            <EmptyState title={strings.search.promptTitle} body={strings.search.promptBody} />
          ) : isError ? (
            <EmptyState
              title={strings.error.generic}
              body={strings.search.errorBody}
              action={<Button variant="outline" onClick={() => void refetch()}>{strings.error.retry}</Button>}
            />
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
              <div className="space-y-6">
                <h2 className="text-headline-md font-headline-md text-on-surface">
                  {strings.search.results(debouncedQuery)}
                </h2>
                <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5">
                  {people.map((person) => (
                    <PersonCard
                      key={person.id}
                      person={person}
                      onClick={() => void navigate({ to: "/person/$id", params: { id: person.id }, search: DEFAULT_BROWSE_SEARCH })}
                    />
                  ))}
                </div>
              </div>
            )
          ) : visibleItems.length === 0 ? (
            items.length === 0 && !showFooter ? (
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
            ) : showFooter && trimmed === debouncedQuery ? (
              // The combined list is still paginating: a tab with no matches on
              // the loaded page may have them later, so don't claim "no results"
              // (and keep load-more).
              <EmptyState
                title={strings.search.noResultsTabYet(TAB_LABELS[filter])}
                body={strings.search.noResultsTabYetBody}
              />
            ) : (
              tabEmptyState(TAB_LABELS[filter])
            )
          ) : (
            <div className="space-y-6">
              <h2 className="text-headline-md font-headline-md text-on-surface">
                {strings.search.results(debouncedQuery)}
              </h2>
              <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5">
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
            </div>
          )}
          {showFooter && trimmed === debouncedQuery && (filter !== "people" || recovery === "refresh") && (
            <div className="mt-6 flex justify-center">
              <LoadMoreButton recovery={recovery} loading={isFetching} onLoadMore={loadMore} />
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
