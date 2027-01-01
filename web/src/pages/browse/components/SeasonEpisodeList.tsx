import { useNavigate } from "@tanstack/react-router";
import { PosterCard } from "@/components/media/PosterCard";
import { ItemActionMenu } from "@/components/media/ItemActionMenu";
import { Skeleton } from "@/components/ui/Skeleton";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { Button } from "@/components/ui/Button";
import type { useSeasonItems } from "@/hooks/use-items";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type SeasonResponse = components["schemas"]["SeasonResponse"];

/** Episodes without art fall back to the season/show poster. */
export function SeasonEpisodeList({
  season,
  query,
  posterFallback,
}: {
  season: SeasonResponse;
  query: ReturnType<typeof useSeasonItems>;
  posterFallback?: string | null;
}) {
  const navigate = useNavigate();
  const { items: episodes, isLoading, isError, refetch, showFooter, recovery, isFetching, loadMore } = query;

  if (isLoading) {
    return (
      <div className="mt-8 grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
        {Array.from({ length: 8 }, (_, i) => (
          <Skeleton key={i} className="aspect-2/3 w-full" />
        ))}
      </div>
    );
  }

  return (
    <div className="mt-8">
      <h2 className="text-headline-md font-headline-md text-on-surface">
        {strings.show.seasonMeta(season.season_number)}
      </h2>
      {isError ? (
        <div role="alert">
          {strings.error.generic}
          <Button onClick={() => void refetch()}>{strings.error.retry}</Button>
        </div>
      ) : episodes.length === 0 ? (
        <p className="mt-3 text-body-md text-on-surface-variant">{strings.library.emptyBody}</p>
      ) : (
        <div className="mt-4 grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
          {episodes.map((episode) => (
            <PosterCard
              key={episode.id}
              item={{ ...episode, poster_url: episode.poster_url ?? posterFallback ?? null }}
              menuContent={
                <ItemActionMenu
                  item={episode}
                  canMarkWatched
                  onPlay={() => void navigate({ to: "/player/$id", params: { id: episode.id } })}
                />
              }
              meta={
                episode.episode_number != null
                  ? strings.detail.episodeNumber(season.season_number, episode.episode_number)
                  : undefined
              }
              onClick={() => void navigate({ to: "/item/$id", params: { id: episode.id } })}
              onPlay={() => void navigate({ to: "/player/$id", params: { id: episode.id } })}
            />
          ))}
        </div>
      )}
      {showFooter && <LoadMoreButton recovery={recovery} loading={isFetching} onLoadMore={loadMore} />}
    </div>
  );
}
