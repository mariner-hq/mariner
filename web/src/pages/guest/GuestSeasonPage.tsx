import { useNavigate, useParams } from "@tanstack/react-router";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { Button } from "@/components/ui/Button";
import { PosterCard } from "@/components/media/PosterCard";
import { GuestFrame } from "@/features/guest/components/GuestFrame";
import { useGuestSeasonItems } from "@/features/guest/hooks/use-guest";
import { strings } from "@/lib/strings";

/** A season's episodes for a guest token; an episode opens the player. */
export function GuestSeasonPage() {
  const { token, seasonId } = useParams({ from: "/share/$token/season/$seasonId" });
  const navigate = useNavigate();
  const { data, status, refetch, fetchNextPage, hasNextPage, isFetchingNextPage } =
    useGuestSeasonItems(token, seasonId);

  if (status === "pending") {
    return <LoadingState label={strings.common.loading} className="min-h-screen" />;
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
        className="min-h-screen"
      />
    );
  }

  const episodes = data.pages.flatMap((page) => page.items);
  const total = data.pages[0]?.total ?? episodes.length;

  return (
    <GuestFrame token={token} title={strings.show.episodesCount(total)}>
      {episodes.length === 0 ? (
        <EmptyState title={strings.guest.browseTitle} body={strings.library.emptyBody} />
      ) : (
        <div className="flex flex-col gap-6">
          <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
            {episodes.map((item) => (
              <PosterCard
                key={item.id}
                item={{
                  ...item,
                  title:
                    item.title ??
                    (item.episode_number != null
                      ? strings.show.episodeTitle(item.episode_number)
                      : null),
                }}
                onClick={() =>
                  void navigate({
                    to: "/share/$token/watch/$id",
                    params: { token, id: item.id },
                  })
                }
              />
            ))}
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
        </div>
      )}
    </GuestFrame>
  );
}
