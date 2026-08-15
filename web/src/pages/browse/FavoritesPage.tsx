import { useNavigate } from "@tanstack/react-router";
import { PosterCard } from "@/components/media/PosterCard";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { Button } from "@/components/ui/Button";
import { useFavorites } from "@/hooks/use-items";
import { strings } from "@/lib/strings";

/** Favorites/watchlist — the user's marked items, newest first. */
export function FavoritesPage() {
  const navigate = useNavigate();
  const { data: favorites = [], isPending, isError, refetch } = useFavorites();

  if (isPending) {
    return <LoadingState label={strings.common.loading} />;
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

  if (favorites.length === 0) {
    return (
      <EmptyState
        title={strings.favorites.emptyTitle}
        body={strings.favorites.emptyBody}
        action={
          <Button variant="accent" onClick={() => void navigate({ to: "/library", search: { library: "", sort: "recent", view: "grid" } })}>
            {strings.favorites.emptyAction}
          </Button>
        }
      />
    );
  }

  return (
    <div className="py-4">
      <div className="mb-8 border-b border-outline-variant/30 pb-4">
        <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{strings.favorites.title}</h1>
        <p className="mt-2 text-numeral-data text-on-surface-variant">{strings.library.items(favorites.length)}</p>
      </div>
      <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
        {favorites.map((item) => (
          <PosterCard
            key={item.id}
            item={item}
            onClick={() => void navigate({ to: "/item/$id", params: { id: item.id } })}
          />
        ))}
      </div>
    </div>
  );
}
