import { type FormEvent } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { Search } from "lucide-react";
import { PosterCard } from "@/components/media/poster-card";
import { EmptyState } from "@/components/ui/empty-state";
import { Tabs, type TabItem } from "@/components/ui/tabs";
import { type MediaType } from "@/lib/constants";
import { useSearchResults } from "@/hooks/use-items";
import { strings } from "@/lib/strings";

type Filter = "all" | MediaType;

const FILTER_TABS: TabItem<Filter>[] = [
  { id: "all", label: strings.search.filterAll },
  { id: "movie", label: strings.search.filterMovies },
  { id: "tv", label: strings.search.filterTv },
  { id: "music", label: strings.search.filterMusic },
];

export function SearchPage() {
  const navigate = useNavigate();
  // Query + filter live in the URL (ADR-033 §2) — deep-linkable and shareable.
  // `?? "all"` guards against routers that don't validate the param (tests).
  const search = useSearch({ from: "/auth-guard/shell/search" });
  const query = search.q;
  const filter: Filter = search.filter ?? "all";

  const trimmed = query.trim().toLowerCase();
  const { data: results } = useSearchResults(query, filter);

  function onQueryChange(value: string) {
    // replace, not push: as-you-type URL sync must not pile up history entries.
    void navigate({ to: "/search", search: { q: value, filter }, replace: true });
  }

  function onFilterChange(value: Filter) {
    void navigate({ to: "/search", search: { q: query, filter: value } });
  }

  function onSubmit(event: FormEvent) {
    event.preventDefault();
    void navigate({ to: "/search", search: { q: query.trim(), filter } });
  }

  return (
    <div className="py-4">
      <form onSubmit={onSubmit} className="relative" role="search">
        <Search className="pointer-events-none absolute left-4 top-1/2 h-5 w-5 -translate-y-1/2 text-on-surface-variant" />
        <input
          type="search"
          value={query}
          onChange={(event) => onQueryChange(event.target.value)}
          placeholder={strings.search.placeholder}
          aria-label={strings.shell.searchLabel}
          autoFocus
          className="w-full rounded-full border border-outline-variant bg-surface-container-high py-3.5 pl-12 pr-4 text-body-lg text-on-surface placeholder:text-on-surface-variant/60 transition-all focus:border-accent-sea-glass focus:outline-none focus:ring-1 focus:ring-accent-sea-glass"
        />
      </form>

      <div className="mt-6">
        <Tabs tabs={FILTER_TABS} value={filter} onValueChange={onFilterChange} />
      </div>

      {trimmed === "" ? (
        <EmptyState title={strings.search.promptTitle} body={strings.search.promptBody} />
      ) : results.length === 0 ? (
        <EmptyState title={strings.search.noResults} body={strings.search.noResultsBody} />
      ) : (
        <div className="mt-8 space-y-6">
          <h2 className="text-headline-md font-headline-md text-on-surface">{strings.search.results(query)}</h2>
          <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
            {results.map((item) => (
              <PosterCard
                key={item.id}
                item={item}
                onClick={() => void navigate({ to: "/item/$id", params: { id: item.id } })}
              />
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
