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
  /** Landscape hero, with a separate portrait layout when absent. */
  backdropUrl?: string | null;
  title: string;
  tagline?: string | null;
  meta?: ReactNode;
  overview?: string | null;
  backLink?: ReactNode;
  badge?: ReactNode;
  chips?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div data-art={Boolean(backdropUrl) || undefined} className="detail-stage relative isolate mt-6 overflow-hidden rounded-2xl bg-surface-container">
      {backdropUrl && (
        <div className="absolute inset-0 -z-10" aria-hidden="true">
          <ArtImage
            src={backdropUrl}
            alt=""
            loading="eager"
            className="size-full object-cover object-[65%_center]"
            fallback={<div className="size-full bg-overlay-scrim" />}
          />
          <div className="detail-shade absolute inset-0" />
        </div>
      )}
      <div className="detail-composition flex flex-col gap-4 p-5 md:flex-row md:items-end md:gap-8 md:p-10">
        <ArtImage
          src={posterUrl}
          alt=""
          loading="eager"
          fallback={<MissingArtwork className="detail-poster aspect-2/3 w-24 shrink-0 rounded-lg md:w-40" />}
          className="detail-poster aspect-2/3 w-24 shrink-0 rounded-lg border border-outline-variant/40 bg-surface-container object-cover shadow-lg md:w-40"
        />
        <div className="detail-copy min-w-0 flex-1 md:max-w-full xl:max-w-[80%]">
          {backLink && <div className="mb-1">{backLink}</div>}
          <div className="flex flex-wrap items-center gap-3">
            <h1 className="min-w-0 wrap-break-word text-headline-lg font-headline-lg tracking-tight text-on-surface md:text-display-hero md:font-display-hero">{title}</h1>
            {badge}
          </div>
          {tagline && (
            <p className="mt-1 max-w-prose text-body-lg italic text-on-surface-variant">{tagline}</p>
          )}
          {meta && <p className="mt-3 text-body-lg font-medium text-on-surface-variant tabular-nums">{meta}</p>}
          {chips && <div className="detail-badges mt-4 flex flex-wrap items-center gap-2">{chips}</div>}
          {overview && (
            <p className="mt-3 max-w-prose text-body-lg leading-relaxed text-on-surface-variant">{overview}</p>
          )}
          {actions && <div className="detail-actions mt-6 flex flex-wrap items-center gap-3">{actions}</div>}
        </div>
      </div>
    </div>
  );
}

/** The player takes media-item ids, resolved from the season's items. */
export function FirstEpisodePlayButton({ seasonId }: { seasonId: string }) {
  const { items } = useSeasonItems(seasonId);
  return <EpisodePlayButton episodeId={items[0]?.id} />;
}

export function EpisodePlayButton({ episodeId }: { episodeId?: string }) {
  const navigate = useNavigate();
  return (
    <Button
      variant="accent"
      className="gap-2"
      disabled={!episodeId}
      onClick={() => episodeId && void navigate({ to: "/player/$id", params: { id: episodeId } })}
    >
      <Play className="h-4 w-4 fill-current" aria-hidden="true" />
      {strings.detail.play}
    </Button>
  );
}
