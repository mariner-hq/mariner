import { useNavigate, useParams } from "@tanstack/react-router";
import { ArtImage } from "@/components/ui/ArtImage";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { GuestFrame } from "@/features/guest/components/GuestFrame";
import { useGuestShow } from "@/features/guest/hooks/use-guest";
import { capitalizeName } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type SeasonResponse = components["schemas"]["SeasonResponse"];

/** A shared show: hero + season cards → the season's episode list. */
export function GuestShowPage() {
  const { token, showId } = useParams({ from: "/share/$token/show/$showId" });
  const navigate = useNavigate();
  const { data, status, refetch } = useGuestShow(token, showId);

  if (status === "pending") {
    return <LoadingState label={strings.common.loading} className="min-h-screen" />;
  }
  if (status === "error") {
    return (
      <ErrorState
        title={strings.error.generic}
        action={
          <button type="button" className="text-accent-sea-glass underline" onClick={() => void refetch()}>
            {strings.error.retry}
          </button>
        }
        className="min-h-screen"
      />
    );
  }

  const { show, seasons } = data;

  return (
    <GuestFrame token={token} title={show.title}>
      <div className="flex flex-col gap-6 md:flex-row">
        <div className="w-full max-w-xs shrink-0 overflow-hidden rounded-lg border border-outline-variant/20 bg-surface-container">
          <ArtImage
            src={show.poster_url}
            alt=""
            fallback={<MissingArtwork className="h-full w-full" />}
            className="aspect-2/3 w-full object-cover"
          />
        </div>
        <p className="max-w-prose text-body-md text-on-surface-variant">
          {show.overview ?? strings.guest.landingBody}
        </p>
      </div>

      <h2 className="mt-10 text-headline-md font-headline-md text-on-surface">
        {strings.show.seasonsLabel}
      </h2>
      {seasons.length === 0 ? (
        <p className="mt-3 text-body-md text-on-surface-variant">{strings.library.emptyBody}</p>
      ) : (
        <div className="mt-4 grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
          {seasons.map((season) => (
            <SeasonCard
              key={season.id}
              season={season}
              posterFallback={show.poster_url}
              onOpen={() =>
                void navigate({
                  to: "/share/$token/season/$seasonId",
                  params: { token, seasonId: season.id },
                })
              }
            />
          ))}
        </div>
      )}
    </GuestFrame>
  );
}

function SeasonCard({
  season,
  posterFallback,
  onOpen,
}: {
  season: SeasonResponse;
  posterFallback?: string | null;
  onOpen: () => void;
}) {
  return (
    <button type="button" aria-label={strings.show.seasonMeta(season.season_number)} onClick={onOpen} className="group text-left">
      <div className="aspect-2/3 w-full overflow-hidden rounded-lg border border-outline-variant/20 bg-surface-container shadow-sm transition-transform duration-200 motion-allowed:group-hover:-translate-y-0.5">
        <ArtImage
          src={season.poster_url ?? posterFallback}
          alt=""
          fallback={<MissingArtwork className="h-full w-full" />}
          className="h-full w-full object-cover"
        />
      </div>
      <h3 className="mt-2 truncate text-body-md font-medium text-on-surface">
        {season.name ? capitalizeName(season.name) : strings.show.seasonMeta(season.season_number)}
      </h3>
      {season.overview && (
        <p className="mt-0.5 line-clamp-2 text-label-md text-on-surface-variant">{season.overview}</p>
      )}
    </button>
  );
}
