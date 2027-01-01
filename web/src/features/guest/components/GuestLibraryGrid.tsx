import { useMemo } from "react";
import { useListingVisit } from "@/hooks/use-listing-visit";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { Search } from "lucide-react";
import { PosterCard } from "@/components/media/PosterCard";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { useGuestLibraryItems } from "@/features/guest/hooks/use-guest";
import { useDebouncedValue } from "@/features/guest/hooks/use-debounced-value";
import { strings } from "@/lib/strings";

/** The shared-library grid: movies/music open the token player, TV entries open
 *  the show page. Includes a debounced title search and "load more" paging. */
export function GuestLibraryGrid({
  token,
  libraryId,
}: {
  token: string;
  libraryId: string | null;
}) {
  const navigate = useNavigate();
  const query = useSearch({ strict: false }).q ?? "";
  const visit = useListingVisit();
  const pending = useMemo(() => ({ query, visit }), [query, visit]);
  const { query: debouncedQuery, visit: settledVisit } = useDebouncedValue(pending, 300);
  const { items: entries, isPending, isError, refetch, loadMore, showFooter, isFetching, recovery } =
    useGuestLibraryItems(token, libraryId, debouncedQuery.trim(), settledVisit);

  const searching = debouncedQuery.trim().length > 0;

  return (
    <div className="flex flex-col gap-6">
      <div className="relative max-w-sm">
        <Search
          className="pointer-events-none absolute start-3 top-1/2 h-4 w-4 -translate-y-1/2 text-on-surface-variant"
          aria-hidden="true"
        />
        <Input
          type="search"
          value={query}
          onChange={(event) => {
            const q = event.target.value || undefined;
            if (libraryId) {
              void navigate({ to: "/share/$token/library/$libraryId", params: { token, libraryId }, search: { q }, replace: true });
            } else {
              void navigate({ to: "/share/$token", params: { token }, search: { q }, replace: true });
            }
          }}
          placeholder={strings.guest.searchPlaceholder}
          aria-label={strings.guest.searchPlaceholder}
          className="ps-9"
        />
      </div>

      {isPending ? <LoadingState label={strings.common.loading} /> : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : entries.length === 0 ? (
        <EmptyState
          title={searching ? strings.guest.noResults : strings.guest.browseTitle}
          body={searching ? strings.guest.noResultsBody : strings.guest.landingBody}
        />
      ) : (
        <>
          <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
            {entries.map((entry) => {
              if (entry.kind === "tv") {
                const show = entry.show;
                return (
                  <PosterCard
                    key={show.id}
                    item={show}
                    onClick={() =>
                      void navigate({
                        to: "/share/$token/show/$showId",
                        params: { token, showId: show.id },
                      })
                    }
                  />
                );
              }
              const item = entry.item;
              return (
                <PosterCard
                  key={item.id}
                  item={item}
                  onClick={() =>
                    void navigate({
                      to: "/share/$token/watch/$id",
                      params: { token, id: item.id },
                    })
                  }
                />
              );
            })}
          </div>

          {showFooter && query.trim() === debouncedQuery.trim() && (
            <div className="flex justify-center">
              <LoadMoreButton recovery={recovery} loading={isFetching} onLoadMore={loadMore} />
            </div>
          )}
        </>
      )}
    </div>
  );
}
