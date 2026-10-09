import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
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

/** The shared-library grid. Movies/music open the token player directly; TV
 *  entries open the show page (seasons → episodes → player). Includes a
 *  debounced title search and "load more" paging. */
export function GuestLibraryGrid({
  token,
  libraryId,
}: {
  token: string;
  libraryId: string | null;
}) {
  const navigate = useNavigate();
  const [query, setQuery] = useState("");
  const debouncedQuery = useDebouncedValue(query, 300);
  const { data, status, refetch, fetchNextPage, hasNextPage, isFetchingNextPage } =
    useGuestLibraryItems(token, libraryId, debouncedQuery.trim());

  if (status === "pending") {
    return <LoadingState label={strings.common.loading} />;
  }
  if (status === "error") {
    return (
      <ErrorState
        title={strings.error.generic}
        action={
          <Button variant="outline" onClick={() => void refetch()}>
            {strings.error.retry}
          </Button>
        }
      />
    );
  }

  const entries = data.pages.flatMap((page) => page.items);
  const searching = debouncedQuery.trim().length > 0;

  return (
    <div className="flex flex-col gap-6">
      <div className="relative max-w-sm">
        <Search
          className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-on-surface-variant"
          aria-hidden="true"
        />
        <Input
          type="search"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={strings.guest.searchPlaceholder}
          aria-label={strings.guest.searchPlaceholder}
          className="pl-9"
        />
      </div>

      {entries.length === 0 ? (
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

          {hasNextPage && (
            <div className="flex justify-center">
              <Button
                variant="outline"
                onClick={() => void fetchNextPage()}
                disabled={isFetchingNextPage}
              >
                {isFetchingNextPage ? strings.common.loading : strings.guest.loadMore}
              </Button>
            </div>
          )}
        </>
      )}
    </div>
  );
}
