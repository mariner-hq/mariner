import { useNavigate } from "@tanstack/react-router";
import { PosterCard } from "@/components/media/PosterCard";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { Button } from "@/components/ui/Button";
import { useGuestLibraryItems } from "@/features/guest/hooks/use-guest";
import { strings } from "@/lib/strings";

/** The shared-library grid. Only playable movie/music entries render: a guest
 *  has no show/season navigation, so TV entries are omitted (documented v1
 *  limit). Clicking a card opens the token-scoped player. */
export function GuestLibraryGrid({
  token,
  libraryId,
}: {
  token: string;
  libraryId: string | null;
}) {
  const navigate = useNavigate();
  const { data, status, refetch } = useGuestLibraryItems(token, libraryId, 0, 100);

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

  const items = data.items.flatMap((entry) => (entry.kind === "tv" ? [] : [entry.item]));

  if (items.length === 0) {
    return <EmptyState title={strings.guest.browseTitle} body={strings.guest.landingBody} />;
  }

  return (
    <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
      {items.map((item) => (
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
      ))}
    </div>
  );
}
