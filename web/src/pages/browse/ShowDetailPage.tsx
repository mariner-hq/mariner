import { useEffect, useState } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { useQueryClient } from "@tanstack/react-query";
import { Search } from "lucide-react";
import { EmptyState } from "@/components/ui/EmptyState";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ResolveMetadataDialog } from "@/components/admin/ResolveMetadataDialog";
import { useCurrentUser } from "@/hooks/use-auth";
import { browseKeys, homeKeys, itemKeys, showKeys } from "@/lib/query-keys";
import { ArtImage } from "@/components/ui/ArtImage";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { usePosterPin } from "@/components/media/PosterHoverProvider";
import { useShow, useRelatedShows } from "@/hooks/use-items";
import { DetailHero, FirstEpisodePlayButton } from "./components/DetailHero";
import { DetailHeroSkeleton } from "./components/DetailHeroSkeleton";
import { RelatedItems } from "./components/RelatedItems";
import { CreditsSection } from "./components/CreditsSection";
import { GenreChips } from "./components/GenreChips";
import { TrailersSection } from "./components/TrailersSection";
import { capitalizeName } from "@/lib/format";
import { strings } from "@/lib/strings";
import { AddToCollectionButton } from "@/components/collections/AddToCollectionButton";
import { useShowRating } from "@/features/profile/hooks/use-show-rating";
import type { components } from "@/types/api";

type SeasonResponse = components["schemas"]["SeasonResponse"];

export function ShowDetailPage() {
  const { id } = useParams({ from: "/auth-guard/shell/show/$id" });
  const navigate = useNavigate();
  const { data, isLoading } = useShow(id);
  const { data: currentUser } = useCurrentUser();
  const isAdmin = currentUser?.is_admin === true;
  const [resolveOpen, setResolveOpen] = useState(false);
  const queryClient = useQueryClient();
  const { related } = useRelatedShows(data?.show.library_id ?? "", data?.show.id ?? "");
  const pinPoster = usePosterPin();
  const showRating = useShowRating();

  useEffect(() => {
    pinPoster(data?.show.poster_url ?? null);
    return () => pinPoster(null);
  }, [pinPoster, data?.show.poster_url]);

  if (isLoading) {
    return <DetailHeroSkeleton posterGrid={4} />;
  }

  if (!data) {
    return <EmptyState title={strings.show.notFound} body={strings.show.notFoundBody} />;
  }

  const { show, seasons } = data;
  const firstSeasonId = seasons.at(0)?.id ?? "";

  return (
    <div className="pb-8">
      <DetailHero
        posterUrl={show.poster_url}
        backdropUrl={show.backdrop_url}
        title={show.title}
        badge={
          show.needs_review ? (
            <Badge variant="warning">{strings.detail.needsReviewBadge}</Badge>
          ) : undefined
        }
        meta={[
          show.year,
          showRating ? show.content_rating : null,
          strings.show.seasonsCount(seasons.length),
        ]
          .filter(Boolean)
          .join(" · ")}
        overview={show.overview}
        chips={<GenreChips genres={data.genres} />}
        actions={
          <>
            <FirstEpisodePlayButton seasonId={firstSeasonId} />
            <AddToCollectionButton targetKind="show" targetId={show.id} />
            <TrailersSection trailers={data.trailers} />
            {isAdmin && (
              <>
                <Button
                  variant="outline"
                  size="icon"
                  aria-label={strings.admin.healthReal.fixMetadata}
                  title={strings.admin.healthReal.fixMetadata}
                  onClick={() => setResolveOpen(true)}
                >
                  <Search className="h-4 w-4" aria-hidden="true" />
                </Button>
                {resolveOpen && (
                  <ResolveMetadataDialog
                    item={{ id: show.id, label: show.title, kind: "show" }}
                    onApplied={() => {
                      void queryClient.invalidateQueries({ queryKey: showKeys.detail(show.id) });
                      void queryClient.invalidateQueries({ queryKey: showKeys.seasonsAll });
                      void queryClient.invalidateQueries({ queryKey: itemKeys.searchAll });
                      void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
                      void queryClient.invalidateQueries({ queryKey: browseKeys.all });
                    }}
                    onClose={() => setResolveOpen(false)}
                  />
                )}
              </>
            )}
          </>
        }
      />

      <div className="mt-10">
        <h2 className="text-headline-md font-headline-md text-on-surface">{strings.show.seasonsLabel}</h2>
        {seasons.length === 0 ? (
          <p className="mt-3 text-body-md text-on-surface-variant">{strings.library.emptyBody}</p>
        ) : (
          <div className="mt-4 grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
            {seasons.map((season) => (
              <SeasonCard key={season.id} season={season} posterFallback={show.poster_url} />
            ))}
          </div>
        )}
      </div>

      <CreditsSection cast={data.cast} crew={data.crew} />

      <RelatedItems
        title={strings.detail.related}
        items={related}
        onSelect={(relatedId) => void navigate({ to: "/show/$id", params: { id: relatedId } })}
      />
    </div>
  );
}

/** Seasons without art fall back to the show's poster, then the Mariner mark. */
function SeasonCard({ season, posterFallback }: { season: SeasonResponse; posterFallback?: string | null }) {
  const navigate = useNavigate();
  return (
    <button
      type="button"
      aria-label={strings.show.seasonMeta(season.season_number)}
      onClick={() => void navigate({ to: "/season/$id", params: { id: season.id } })}
      className="group text-start"
    >
      {/* Aspect lives on the frame so a missing poster's logo fills the same portrait box as enriched seasons. */}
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
      {(season.year || season.air_date) && (
        <p className="mt-0.5 text-label-md text-on-surface-variant">
          {[season.year, season.air_date ? new Date(season.air_date * 1000).getFullYear() : null]
            .filter(Boolean)
            .join(" · ")}
        </p>
      )}
      {season.overview && (
        <p className="mt-0.5 line-clamp-2 text-label-md text-on-surface-variant">{season.overview}</p>
      )}
    </button>
  );
}
