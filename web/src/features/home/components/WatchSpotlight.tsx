import { ArrowUpRight, Clapperboard, Play } from "lucide-react";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { ArtImage } from "@/components/ui/ArtImage";
import { Button } from "@/components/ui/Button";
import { watchProgress } from "@/features/home/lib/home-spotlight";
import { useShowRating } from "@/features/profile/hooks/use-show-rating";
import { formatDuration } from "@/lib/format";
import { itemDisplayTitle } from "@/lib/item-title";
import { strings } from "@/lib/strings";
import { cssVars } from "@/lib/utils";
import type { components } from "@/types/api";

type Item = components["schemas"]["ItemResponse"];
type Show = components["schemas"]["ShowResponse"];

interface WatchSpotlightProps {
  media: Item | Show;
  label: string;
  context?: string | null;
  simple: boolean;
  resumeItem?: Item;
  onDetails: () => void;
  onPlay?: () => void;
}

export function WatchSpotlight({ media, label, context, simple, resumeItem, onDetails, onPlay }: WatchSpotlightProps) {
  const showRating = useShowRating();
  const progress = resumeItem ? watchProgress(resumeItem) : null;
  const title = itemDisplayTitle(media) ?? strings.home.untitled;
  const metadata = [
    context || strings.detail.yearAndRating(media.year, showRating ? media.content_rating : null),
    progress ? strings.home.minutesLeft(formatDuration(Math.ceil(progress.remaining / 60) * 60)) : null,
  ].filter(Boolean).join(" · ");

  return (
    <article data-art={!simple || undefined} className="home-watch relative isolate flex min-w-0 flex-col justify-between overflow-hidden rounded-xl border border-outline-variant/35 bg-surface-container text-on-surface">
      {!simple && (
        <div className="absolute inset-0 -z-10" aria-hidden="true">
          <ArtImage
            src={media.backdrop_url || media.poster_url}
            alt=""
            loading="eager"
            fetchPriority="high"
            className="size-full object-cover"
            fallback={<MissingArtwork className="size-full opacity-35" />}
          />
        </div>
      )}
      <div className="home-watch-content flex min-w-0 flex-1 flex-col justify-between gap-10 p-4 md:p-6">
        <p className="spotlight-label">
          <Clapperboard aria-hidden="true" />
          {label}
        </p>
        <div className="min-w-0">
          <h2 data-short={title.length <= 16 || undefined} className="wrap-break-word text-balance font-bold">
            {title}
          </h2>
          {metadata && <p className="mt-2 text-body-md tabular-nums">{metadata}</p>}
          <div className="mt-4 flex flex-wrap gap-2">
            {onPlay && (
              <Button type="button" variant="accent" className="min-h-11" onClick={onPlay}>
                <Play className="size-4 fill-current" aria-hidden="true" />
                {resumeItem ? strings.home.resume : strings.detail.play}
              </Button>
            )}
            <Button type="button" variant={onPlay ? "outline" : "accent"} className={onPlay && !simple ? "hero-action min-h-11 text-on-media" : "min-h-11"} aria-label={strings.home.openTrackDetails(title)} onClick={onDetails}>
              {strings.home.details}
              <ArrowUpRight className="size-4" aria-hidden="true" />
            </Button>
          </div>
        </div>
      </div>
      {progress && (
        <div className="h-1 bg-outline-variant" aria-hidden="true">
          <div className="w-fill h-full bg-accent-sea-glass" style={cssVars({ "--fill": `${progress.fraction * 100}%` })} />
        </div>
      )}
    </article>
  );
}
