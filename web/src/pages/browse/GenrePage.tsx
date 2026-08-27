import { useNavigate, useParams } from "@tanstack/react-router";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { PosterCard } from "@/components/media/PosterCard";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { useGenre, useGenreItems } from "@/hooks/use-genres";
import { entryId, entryPosterCard, isTvEntry } from "@/lib/library-item";
import { titleCase } from "@/lib/format";
import { strings } from "@/lib/strings";

export function GenrePage() {
  const { id } = useParams({ from: "/auth-guard/shell/genre/$id" });
  const navigate = useNavigate();
  const { data: genre, isLoading: genreLoading } = useGenre(id);
  const { items, hasMore, loadMore, isLoading, isFetching, isError, refetch } = useGenreItems(id);

  // The ambient backdrop echoes the first tagged item with art (never blank
  // while this page has any poster-bearing entry).
  usePosterDefault(items.map(entryPosterCard).find((item) => item.poster_url)?.poster_url ?? null);

  if (genreLoading || isLoading) {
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
    <div className="pb-8">
      <header className="px-4 pt-6 md:px-6">
        <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{titleCase(genre.name)}</h1>
        <p className="mt-2 text-numeral-data text-on-surface-variant">{strings.genre.items(genre.item_count)}</p>
      </header>

      {isError && (
        <ErrorState
          className="mx-4 mt-6 md:mx-6"
          title={strings.error.generic}
          action={
            <Button variant="outline" size="sm" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      )}

      {!isError && items.length === 0 && (
          <EmptyState
            className="mt-6"
            title={strings.genre.noItemsTitle}
            body={strings.genre.noItemsBody}
          />
      )}

      {!isError && items.length > 0 && (
        <div className="mt-10 grid grid-cols-2 gap-x-4 gap-y-8 px-4 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5 md:px-6">
          {items.map((entry) => (
            <PosterCard
              key={entryId(entry)}
              item={entryPosterCard(entry)}
              onClick={() => {
                if (isTvEntry(entry)) {
                  void navigate({ to: "/show/$id", params: { id: entry.show.id } });
                } else {
                  void navigate({ to: "/item/$id", params: { id: entry.item.id } });
                }
              }}
            />
          ))}
        </div>
      )}

      {hasMore && (
        <div className="mt-8 flex justify-center">
          <LoadMoreButton loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}
    </div>
  );
}
