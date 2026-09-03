import { useState } from "react";
import { ChevronLeft, ChevronRight, Play } from "lucide-react";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { useSetPosterHover } from "@/components/media/PosterHoverProvider";
import { ArtImage } from "@/components/ui/ArtImage";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** One spotlight slide — the presentational surface the home page maps its
 *  newest entries onto. Routing stays at the page: the hero only knows what
 *  to show and which callbacks to fire. */
export interface CinemaHeroSlide {
  id: string;
  title: string | null;
  /** Uppercase kicker above the title (e.g. the first genre). */
  eyebrow?: string;
  /** Meta line under the title (e.g. "2024 · PG-13 · 2h 18m"). */
  meta?: string;
  overview?: string | null;
  /** Landscape backdrop; the poster stays the fallback when art is missing. */
  artUrl: string | null | undefined;
  /** Movie/music entries are directly playable; whole TV shows are not. */
  playable: boolean;
}

export interface CinemaHeroProps {
  slides: CinemaHeroSlide[];
  /** Open the active slide's detail page. */
  onOpen: (slide: CinemaHeroSlide) => void;
  /** Start playback — only reachable for playable slides. */
  onPlay: (slide: CinemaHeroSlide) => void;
}

/** Single-feature cinema carousel — the home hero (design-system §11.2):
 *  backdrop art with scrims, floating chevrons, and pill dots. Manual
 *  navigation only (calm by default — no autoplay). */
export function CinemaHero({ slides, onOpen, onPlay }: CinemaHeroProps) {
  const [index, setIndex] = useState(0);
  const setHoveredSrc = useSetPosterHover();
  const count = slides.length;
  if (count === 0) return null;
  // Clamp defensively: a slide list that shrinks between renders must not
  // leave the carousel pointing past the end.
  const safeIndex = Math.min(index, count - 1);
  const active = slides[safeIndex];
  const showSlide = (target: number) => setIndex(Math.min(target, count - 1));
  const prev = () => setIndex((current) => (current - 1 + count) % count);
  const next = () => setIndex((current) => (current + 1) % count);

  return (
    <div className="relative">
      <div
        className="relative h-80 overflow-hidden rounded-2xl border border-outline-variant/40 bg-surface-container shadow-2xl md:h-96 lg:h-105"
        // Hovering the hero echoes its art through the shell's ambient wash —
        // the "glowing aura" around the panel (design-system §8).
        onMouseEnter={() => {
          if (active.artUrl) setHoveredSrc(active.artUrl);
        }}
        onMouseLeave={() => setHoveredSrc(null)}
      >
        {/* Keyed by id: switching the slide swaps the whole layer in one go. */}
        <div key={active.id} className="absolute inset-0">
          <ArtImage
            src={active.artUrl}
            alt=""
            loading="eager"
            fallback={<MissingArtwork className="h-full w-full" />}
            className="h-full w-full object-cover"
          />
          {/* Left-to-right + bottom scrims keep the copy legible and blend the
              panel into the page (design-system §6 hero treatment). */}
          <div className="absolute inset-0 bg-linear-to-r from-background/95 via-background/50 to-background/10" />
          <div className="absolute inset-0 bg-linear-to-t from-background/90 via-transparent to-background/30" />
        </div>

        <div className="relative z-10 flex h-full items-end p-6 sm:p-10">
          <div className="max-w-2xl space-y-3">
            {active.eyebrow && (
              <p className="text-label-md uppercase tracking-widest text-accent-sea-glass">{active.eyebrow}</p>
            )}
            {active.title && (
              <h3 className="text-headline-lg font-headline-lg tracking-tight text-on-surface sm:text-display-hero sm:font-display-hero">
                {active.title}
              </h3>
            )}
            {active.meta && <p className="text-numeral-data font-numeral-data text-on-surface-variant">{active.meta}</p>}
            {active.overview && (
              <p className="line-clamp-2 max-w-prose text-body-md leading-relaxed text-on-surface-variant">
                {active.overview}
              </p>
            )}
            <div className="flex flex-wrap items-center gap-3 pt-2">
              {active.playable && (
                <Button variant="inverse" size="lg" className="gap-2 rounded-full" onClick={() => onPlay(active)}>
                  <Play className="h-4 w-4 fill-current" aria-hidden="true" />
                  {strings.itemActions.play}
                </Button>
              )}
              <Button
                variant="outline"
                className="rounded-full border-white/15 bg-black/40 text-on-surface backdrop-blur-md transition hover:border-white/25 hover:bg-black/60"
                onClick={() => onOpen(active)}
              >
                {strings.home.moreInfo}
              </Button>
            </div>
          </div>
        </div>
      </div>

      {/* Carousel controls — only meaningful with more than one slide. */}
      {count > 1 && (
        <>
          <button
            type="button"
            aria-label={strings.home.heroPrevious}
            onClick={prev}
            className="absolute left-3 top-1/2 z-20 flex h-10 w-10 -translate-y-1/2 items-center justify-center rounded-full border border-white/15 bg-black/50 text-on-surface backdrop-blur-md transition hover:bg-black/75 md:-left-5"
          >
            <ChevronLeft className="h-5 w-5" aria-hidden="true" />
          </button>
          <button
            type="button"
            aria-label={strings.home.heroNext}
            onClick={next}
            className="absolute right-3 top-1/2 z-20 flex h-10 w-10 -translate-y-1/2 items-center justify-center rounded-full border border-white/15 bg-black/50 text-on-surface backdrop-blur-md transition hover:bg-black/75 md:-right-5"
          >
            <ChevronRight className="h-5 w-5" aria-hidden="true" />
          </button>
          <div className="absolute inset-x-0 bottom-4 z-20 flex items-center justify-center gap-1.5">
            {slides.map((slide, dotIndex) => (
              <button
                key={`${slide.id}-${dotIndex}`}
                type="button"
                aria-label={strings.home.heroSlide(dotIndex + 1)}
                aria-current={dotIndex === safeIndex ? "true" : undefined}
                onClick={() => showSlide(dotIndex)}
                className={cn(
                  "h-1.5 rounded-full transition-all duration-200",
                  dotIndex === safeIndex
                    ? "w-6 bg-on-surface"
                    : "w-1.5 bg-on-surface/40 hover:bg-on-surface/70",
                )}
              />
            ))}
          </div>
        </>
      )}
    </div>
  );
}
