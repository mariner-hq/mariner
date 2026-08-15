import { useNavigate, useParams } from "@tanstack/react-router";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { PosterCard } from "@/components/media/PosterCard";
import { useGenre, useGenreItems } from "@/hooks/use-genres";
import { titleCase } from "@/lib/format";
import { strings } from "@/lib/strings";

export function GenrePage() {
  const { id } = useParams({ from: "/auth-guard/shell/genre/$id" });
  const navigate = useNavigate();
  const { data: genre, isLoading: genreLoading } = useGenre(id);
  const { items, hasMore, loadMore, isLoading, isError, refetch } = useGenreItems(id);

  if (genreLoading) {
    return <LoadingState label={strings.genre.loading} />;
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

      {!isError && items.length > 0 && (
        <div className="mt-10 grid grid-cols-2 gap-x-4 gap-y-8 px-4 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5 md:px-6">
          {items.map((item) => (
            <PosterCard
              key={item.id}
              item={item}
              onClick={() => void navigate({ to: "/item/$id", params: { id: item.id } })}
            />
          ))}
        </div>
      )}

      {!isError && items.length === 0 && !isLoading && (
        <p className="mt-10 px-4 text-body-md text-on-surface-variant md:px-6">{strings.library.emptyBody}</p>
      )}

      {hasMore && (
        <div className="mt-8 flex justify-center">
          <Button variant="outline" onClick={loadMore} disabled={isLoading}>
            {isLoading ? strings.library.loading : strings.library.loadMore}
          </Button>
        </div>
      )}
    </div>
  );
}
