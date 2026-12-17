import { useEffect, useState } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Wrench } from "lucide-react";
import { EmptyState } from "@/components/ui/EmptyState";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ResolveMetadataDialog } from "@/components/admin/ResolveMetadataDialog";
import { useCurrentUser } from "@/hooks/use-auth";
import { browseKeys, homeKeys, itemKeys, showKeys } from "@/lib/query-keys";
import { usePosterPin } from "@/components/media/PosterHoverProvider";
import { DetailHero, FirstEpisodePlayButton } from "./components/DetailHero";
import { DetailHeroSkeleton } from "./components/DetailHeroSkeleton";
import { RelatedItems } from "./components/RelatedItems";
import { SeasonEpisodeList } from "./components/SeasonEpisodeList";
import { CreditsSection } from "./components/CreditsSection";
import { GenreChips } from "./components/GenreChips";
import { TrailersSection } from "./components/TrailersSection";
import { useSeason, useSeasonItems, useShow, useRelatedShows } from "@/hooks/use-items";
import { capitalizeName } from "@/lib/format";
import { strings } from "@/lib/strings";

export function SeasonPage() {
  const { id } = useParams({ from: "/auth-guard/shell/season/$id" });
  const navigate = useNavigate();
  const { data, isLoading } = useSeason(id);
  const { data: episodePage } = useSeasonItems(id);
  // The season DTO only carries the show's id/title — fetch the show for a fallback poster.
  const { data: showDetail } = useShow(data?.show.id ?? "");
  const { data: currentUser } = useCurrentUser();
  const isAdmin = currentUser?.is_admin === true;
  const [resolveOpen, setResolveOpen] = useState(false);
  const queryClient = useQueryClient();
  // Seasons recommend shows like the show page; the current show is excluded by id so it never
  // appears in its own row.
  const { related } = useRelatedShows(showDetail?.show.library_id ?? "", showDetail?.show.id ?? "");
  const pinPoster = usePosterPin();

  const seasonArt: string | null =
    data != null ? (data.season.poster_url ?? showDetail?.show.poster_url ?? null) : null;
  // The wash prefers the season's own backdrop, then the show's, then the resolved poster.
  const seasonBackdrop: string | null =
    data != null
      ? (data.season.backdrop_url ?? showDetail?.show.backdrop_url ?? seasonArt)
      : null;
  useEffect(() => {
    pinPoster(seasonArt);
    return () => pinPoster(null);
  }, [pinPoster, seasonArt]);

  if (isLoading) {
    return <DetailHeroSkeleton posterGrid={4} />;
  }

  if (!data) {
    return <EmptyState title={strings.season.notFound} body={strings.season.notFoundBody} />;
  }

  const { season, show } = data;
  const episodeTotal = episodePage?.total ?? null;

  return (
    <div className="pb-8">
      <DetailHero
        posterUrl={seasonArt}
        backdropUrl={seasonBackdrop}
        title={season.name ? capitalizeName(season.name) : strings.show.seasonMeta(season.season_number)}
        badge={
          season.needs_review ? (
            <Badge variant="warning">{strings.detail.needsReviewBadge}</Badge>
          ) : undefined
        }
        meta={[season.year, episodeTotal != null ? strings.show.episodesCount(episodeTotal) : null]
          .filter(Boolean)
          .join(" · ")}
        overview={season.overview}
        chips={<GenreChips genres={data.genres} />}
        backLink={
          <button
            type="button"
            aria-label={strings.show.backToShow(show.title)}
            onClick={() => void navigate({ to: "/show/$id", params: { id: show.id } })}
            className="inline-flex items-center gap-1.5 text-label-md text-on-surface-variant transition-colors hover:text-accent-sea-glass"
          >
            <ArrowLeft className="h-3.5 w-3.5" aria-hidden="true" />
            {strings.show.backToShow(show.title)}
          </button>
        }
        actions={
          <>
            <FirstEpisodePlayButton seasonId={season.id} />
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
                  <Wrench className="h-4 w-4" aria-hidden="true" />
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

      <SeasonEpisodeList season={season} posterFallback={seasonArt} />

      {/* The season's cast/crew — the episode-aggregated rollup from the API. */}
      <CreditsSection cast={data.cast} crew={data.crew} />

      <RelatedItems
        title={strings.detail.related}
        items={related}
        onSelect={(relatedId) => void navigate({ to: "/show/$id", params: { id: relatedId } })}
      />
    </div>
  );
}
