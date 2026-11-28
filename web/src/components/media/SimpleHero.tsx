import { Play } from "lucide-react";
import { ArtImage } from "@/components/ui/ArtImage";
import { Button } from "@/components/ui/Button";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { useSetPosterHover } from "@/components/media/PosterHoverProvider";
import { strings } from "@/lib/strings";
import type { CinemaHeroSlide } from "@/components/media/CinemaHero";

/** The `simple` hero role: one static spotlight instead of the auto-advancing
 *  cinema carousel. Same data, calmer shape — selected by the theme's
 *  `data-hero` role, never by a component fork on a theme id. */
export function SimpleHero({
  slide,
  onOpen,
  onPlay,
}: {
  slide: CinemaHeroSlide;
  onOpen: (slide: CinemaHeroSlide) => void;
  onPlay: (slide: CinemaHeroSlide) => void;
}) {
  const setHoveredSrc = useSetPosterHover();

  return (
    <div
      className="relative h-64 overflow-hidden rounded-2xl border border-outline-variant/40 bg-surface-container shadow-2xl md:h-80"
      onMouseEnter={() => {
        if (slide.artUrl) setHoveredSrc(slide.artUrl);
      }}
      onMouseLeave={() => setHoveredSrc(null)}
    >
      <ArtImage
        src={slide.artUrl}
        alt=""
        loading="eager"
        decoding="sync"
        fallback={<MissingArtwork className="h-full w-full" />}
        className="h-full w-full object-cover"
      />
      <div className="absolute inset-0 bg-linear-to-t from-background/95 via-background/50 to-transparent" />

      <div className="relative z-10 flex h-full items-end p-6 sm:p-8">
        <div className="max-w-2xl space-y-2">
          {slide.eyebrow && (
            <p className="text-label-md uppercase tracking-widest text-accent-sea-glass">
              {slide.eyebrow}
            </p>
          )}
          {slide.title && (
            <h2 className="text-headline-lg font-headline-lg tracking-tight text-on-surface">
              {slide.title}
            </h2>
          )}
          {slide.meta && (
            <p className="text-numeral-data font-numeral-data text-on-surface-variant">
              {slide.meta}
            </p>
          )}
          <div className="flex flex-wrap items-center gap-3 pt-2">
            {slide.playable && (
              <Button
                variant="inverse"
                size="lg"
                className="gap-2 rounded-full"
                onClick={() => onPlay(slide)}
              >
                <Play className="h-4 w-4 fill-current" aria-hidden="true" />
                {strings.itemActions.play}
              </Button>
            )}
            <Button
              variant="outline"
              className="rounded-full border-[var(--theme-hero-button-border)] bg-[var(--theme-hero-button-bg)] text-on-media backdrop-blur-md transition hover:border-[var(--theme-hero-button-border-hover)] hover:bg-[var(--theme-hero-button-bg-hover)]"
              onClick={() => onOpen(slide)}
            >
              {strings.home.moreInfo}
            </Button>
          </div>
        </div>
      </div>
    </div>
  );
}
