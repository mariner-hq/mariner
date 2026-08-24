import { useNavigate } from "@tanstack/react-router";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Button } from "@/components/ui/Button";
import { useGenres } from "@/hooks/use-genres";
import { titleCase } from "@/lib/format";
import { strings } from "@/lib/strings";

/** All genres the library knows about, each with its item count — browsing by
 *  genre taxonomy (the "Genres" nav destination). */
export function GenresListPage() {
  const navigate = useNavigate();
  const {
    data: genres = [],
    isLoading,
    isError,
    refetch,
  } = useGenres();

  if (isLoading) {
    return (
      <div className="pb-8">
        <header className="px-4 pt-6 md:px-6">
          <div className="h-10 w-40 animate-pulse rounded bg-surface-container-high" />
          <div className="mt-2 h-5 w-24 animate-pulse rounded bg-surface-container-high" />
        </header>
        <PosterGridSkeleton count={12} className="mt-10 px-4 md:px-6" />
      </div>
    );
  }

  if (isError) {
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

  if (genres.length === 0) {
    return <EmptyState title={strings.genresList.emptyTitle} body={strings.genresList.emptyBody} />;
  }

  return (
    <div className="pb-8">
      <header className="px-4 pt-6 md:px-6">
        <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{strings.genresList.title}</h1>
        <p className="mt-2 text-numeral-data text-on-surface-variant">{strings.genresList.count(genres.length)}</p>
      </header>
      <div className="mt-8 grid grid-cols-2 gap-4 px-4 sm:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 md:px-6">
        {genres.map((genre) => (
          <button
            key={genre.id}
            type="button"
            onClick={() => void navigate({ to: "/genre/$id", params: { id: genre.id } })}
            className="group flex flex-col justify-between rounded-xl border border-outline-variant/20 bg-surface-container p-5 text-left transition-all hover:-translate-y-0.5 hover:border-accent-sea-glass/40 hover:bg-surface-container-high focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          >
            <span className="text-headline-sm font-headline-sm leading-tight text-on-surface transition-colors group-hover:text-accent-sea-glass">
              {titleCase(genre.name)}
            </span>
            <span className="mt-4 text-label-md text-on-surface-variant">{strings.genresList.itemCount(genre.item_count)}</span>
          </button>
        ))}
      </div>
    </div>
  );
}
