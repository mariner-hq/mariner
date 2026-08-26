import { useNavigate } from "@tanstack/react-router";
import { Play } from "lucide-react";
import type { ReactNode } from "react";
import { ArtImage } from "@/components/ui/ArtImage";
import { Button } from "@/components/ui/Button";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { useSeasonItems } from "@/hooks/use-items";
import { strings } from "@/lib/strings";

export function DetailHero({
  posterUrl,
  backdropUrl,
  title,
  tagline,
  meta,
  overview,
  backLink,
  badge,
  chips,
  actions,
}: {
  posterUrl: string | null | undefined;
  /** Landscape wash behind the hero — falls back to the poster when absent. */
  backdropUrl?: string | null;
  title: string;
  /** Italicized one-liner under the title (movies). */
  tagline?: string | null;
  meta?: ReactNode;
  overview?: string | null;
  backLink?: ReactNode;
  badge?: ReactNode;
  chips?: ReactNode;
  actions?: ReactNode;
}) {
  // The background layer wants landscape art; the poster (portrait) stays the
  // universal fallback so art-less items keep the current look (ADR-068).
  const wash = backdropUrl ?? posterUrl;
  return (
    <>
      <div className="relative -mx-gutter-mobile h-72 overflow-hidden md:-mx-gutter-desktop md:h-96">
        <ArtImage
          src={wash}
          alt=""
          loading="eager"
          fallback={<MissingArtwork className="h-full w-full" />}
          className="h-full w-full scale-105 object-cover opacity-40"
        />
        <div className="absolute inset-0 bg-linear-to-t from-background via-background/40 to-transparent" />
      </div>

      <div className="relative z-10 -mt-24 flex flex-col gap-6 md:-mt-28 md:flex-row md:items-end">
        <ArtImage
          src={posterUrl}
          alt={title}
          loading="eager"
          fallback={<MissingArtwork className="h-56 w-40 rounded-xl md:h-64 md:w-44" />}
          className="h-56 w-40 shrink-0 self-start rounded-xl border border-outline-variant/40 bg-surface-container object-cover shadow-2xl md:h-64 md:w-44"
        />
        <div className="min-w-0 flex-1">
          {backLink && <div className="mb-1">{backLink}</div>}
          <div className="flex flex-wrap items-center gap-3">
            <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{title}</h1>
            {badge}
          </div>
          {tagline && (
            <p className="mt-1 max-w-prose text-body-lg italic text-on-surface-variant">{tagline}</p>
          )}
          {meta && <p className="mt-2 text-numeral-data text-on-surface-variant">{meta}</p>}
          {chips && <div className="mt-3 flex flex-wrap gap-2">{chips}</div>}
          {overview && (
            <p className="mt-3 max-w-prose text-body-lg leading-relaxed text-on-surface-variant">{overview}</p>
          )}
          {actions && <div className="mt-5 flex flex-wrap items-center gap-3">{actions}</div>}
        </div>
      </div>
    </>
  );
}

/** The player takes media-item ids, resolved from the season's items. */
export function FirstEpisodePlayButton({ seasonId }: { seasonId: string }) {
  const navigate = useNavigate();
  const { data: page } = useSeasonItems(seasonId);
  const firstEpisode = page?.items[0];
  return (
    <Button
      variant="accent"
      className="gap-2"
      disabled={!firstEpisode}
      onClick={() => firstEpisode && void navigate({ to: "/player/$id", params: { id: firstEpisode.id } })}
    >
      <Play className="h-4 w-4 fill-current" aria-hidden="true" />
      {strings.detail.play}
    </Button>
  );
}
