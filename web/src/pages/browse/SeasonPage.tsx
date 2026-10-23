import { useEffect } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { ArrowLeft } from "lucide-react";
import { EmptyState } from "@/components/ui/EmptyState";
import { Badge } from "@/components/ui/Badge";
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
  // The season DTO only carries the show's id/title — fetch the show for its
  // poster so a season without art of its own can fall back to the show's.
  const { data: showDetail } = useShow(data?.show.id ?? "");
  // Seasons recommend shows, same as the show page (the current show is
  // excluded via its id — a season's own show must not appear in the row).
  const { related } = useRelatedShows(showDetail?.show.library_id ?? "", showDetail?.show.id ?? "");
  const pinPoster = usePosterPin();

  const seasonArt: string | null =
    data != null ? (data.season.poster_url ?? showDetail?.show.poster_url ?? null) : null;
  // The wash prefers landscape: the season's own backdrop, else the show's,
  // else the resolved poster.
  const seasonBackdrop: string | null =
    data != null
      ? (data.season.backdrop_url ?? showDetail?.show.backdrop_url ?? seasonArt)
      : null;
  useEffect(() => {
    pinPoster(seasonArt);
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
