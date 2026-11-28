import { DEFAULT_BROWSE_SEARCH } from "@/lib/browse-search";
import { useNavigate } from "@tanstack/react-router";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { ArtImage } from "@/components/ui/ArtImage";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Button } from "@/components/ui/Button";
import { useGenres } from "@/hooks/use-genres";
import { titleCase } from "@/lib/format";
import { strings } from "@/lib/strings";

/** All genres the library knows about, each with its item count and a
 *  representative poster — browsing by genre taxonomy (the "Genres" nav
 *  destination). */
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
            aria-label={titleCase(genre.name)}
            onClick={() => void navigate({ to: "/genre/$id", params: { id: genre.id }, search: DEFAULT_BROWSE_SEARCH })}
            className="group relative aspect-video overflow-hidden rounded-xl border border-outline-variant/20 bg-surface-container text-left transition-all hover:-translate-y-0.5 hover:border-accent-sea-glass/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          >
            <ArtImage
              src={genre.image_url ?? null}
              alt=""
              fallback={<MissingArtwork className="h-full w-full" />}
              className="absolute inset-0 h-full w-full object-cover transition-transform duration-300 group-hover:scale-105"
            />
            <span
              aria-hidden="true"
              className="absolute inset-0 bg-gradient-to-t from-overlay-scrim via-overlay-scrim/35 to-transparent"
            />
            <span className="relative flex h-full flex-col justify-end p-4">
              <span className="text-headline-sm font-headline-sm leading-tight text-on-media transition-colors group-hover:text-on-media-accent">
                {titleCase(genre.name)}
              </span>
              <span className="mt-1 text-label-md text-on-media/70">
                {strings.genresList.itemCount(genre.item_count)}
              </span>
            </span>
          </button>
        ))}
      </div>
    </div>
  );
}
