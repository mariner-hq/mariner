import { useEffect, useState } from "react";
import { ChevronLeft, ChevronRight, Heart, Play } from "lucide-react";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { useSetPosterHover } from "@/components/media/PosterHoverProvider";
import { useToggleFavorite } from "@/hooks/use-items";
import { useQueryCacheData } from "@/hooks/use-query-cache";
import { itemKeys } from "@/lib/query-keys";
import { ArtImage } from "@/components/ui/ArtImage";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];

const AUTOPLAY_MS = 10_000;

/** The presentational slide shape the home page maps its newest entries onto. */
export interface CinemaHeroSlide {
  id: string;
  title: string | null;
  /** Rendered uppercase above the title. */
  eyebrow?: string;
  meta?: string;
  overview?: string | null;
  artUrl: string | null | undefined;
  /** Movies/music play directly; whole TV shows don't. Only playable slides
   *  carry a favorite heart — the favorites API is item-level. */
  playable: boolean;
  favorited?: boolean;
}

export interface CinemaHeroProps {
  slides: CinemaHeroSlide[];
  onOpen: (slide: CinemaHeroSlide) => void;
  onPlay: (slide: CinemaHeroSlide) => void;
}

/** `object-fill` because the panel is wider than 16:9 and the art must stretch
 *  edge-to-edge rather than crop or letterbox. `eager` + `decoding="sync"`
 *  avoids Chromium leaving images in these overflow-hidden layers unpainted (a
 *  black frame only a refresh clears). */
function SlideArtwork({ artUrl }: { artUrl: string | null | undefined }) {
  return (
    <ArtImage
      src={artUrl}
      alt=""
      loading="eager"
      decoding="sync"
      fallback={<MissingArtwork className="h-full w-full" />}
      className="h-full w-full object-fill"
    />
  );
}

/** Icon-only favorite toggle mirroring the poster-card heart. A favorite made on
 *  the detail page shows instantly; otherwise the mutation's settle invalidates
 *  the home feed, which refreshes the slide's server state. */
function SlideFavorite({ itemId, favorited }: { itemId: string; favorited: boolean }) {
  const toggle = useToggleFavorite(itemId);
  // The useQuery observer doesn't re-render on setQueryData (React 19 +
  // TanStack Query 5), so read the optimistically-updated value from the cache.
  const cachedItem = useQueryCacheData<ItemResponse>(itemKeys.detail(itemId));
  const isFavorited = cachedItem?.favorited ?? favorited;
  return (
    <button
      type="button"
      aria-label={isFavorited ? strings.itemActions.removeFavorite : strings.itemActions.addFavorite}
      aria-pressed={isFavorited}
      disabled={toggle.isPending}
      onClick={() => toggle.mutate({ favorited: isFavorited })}
      className="flex h-10 w-10 items-center justify-center hero-action rounded-full border text-on-media shadow-lg backdrop-blur-md transition-colors hover:text-on-media-accent disabled:opacity-60"
    >
      <Heart className={cn("h-5 w-5", isFavorited && "fill-current text-on-media-accent")} aria-hidden="true" />
    </button>
  );
}

/** Cinema hero carousel: backdrop art with scrims, chevrons and dots. Advances
 *  every 10s, pausing while hovered or focused and never for reduced-motion users. */
export function CinemaHero({ slides, onOpen, onPlay }: CinemaHeroProps) {
  const [index, setIndex] = useState(0);
  const [paused, setPaused] = useState(false);
  const setHoveredSrc = useSetPosterHover();
  const count = slides.length;

  // The interval restarts on every index change, so the next tick is always a full
  // 10s away and a manual choice isn't overridden a moment later.
  useEffect(() => {
    if (count <= 1 || paused) return undefined;
    if (typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      return undefined;
    }
    const id = window.setInterval(() => setIndex((current) => (current + 1) % count), AUTOPLAY_MS);
    return () => window.clearInterval(id);
  }, [count, paused, index]);

  if (count === 0) return null;
  // Clamp defensively: a shrinking slide list must not point past the end.
  const safeIndex = Math.min(index, count - 1);
  const active = slides[safeIndex];
  const showSlide = (target: number) => setIndex(Math.min(target, count - 1));
  const prev = () => setIndex((current) => (current - 1 + count) % count);
  const next = () => setIndex((current) => (current + 1) % count);

  return (
    // Hover/focus pauses autoplay so a slide isn't yanked away while reading.
    <div
      className="relative"
      onMouseEnter={() => setPaused(true)}
      onMouseLeave={() => setPaused(false)}
      onFocus={() => setPaused(true)}
      onBlur={() => setPaused(false)}
    >
      <div
        className="relative hero-stage overflow-hidden rounded-2xl border border-outline-variant/40 bg-surface-container shadow-2xl"
        // Echo the hero's art through the shell's ambient wash.
        onMouseEnter={() => {
          if (active.artUrl) setHoveredSrc(active.artUrl);
        }}
        onMouseLeave={() => setHoveredSrc(null)}
      >
        <div key={active.id} className="absolute inset-0">
          <SlideArtwork artUrl={active.artUrl} />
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
                className="hero-action rounded-full text-on-media backdrop-blur-md transition"
                onClick={() => onOpen(active)}
              >
                {strings.home.moreInfo}
              </Button>
            </div>
          </div>
        </div>

        {/* Keyed by slide so each spotlight starts from its own favorite state. */}
        {active.playable && (
          <div className="absolute right-4 top-4 z-20">
            <SlideFavorite key={active.id} itemId={active.id} favorited={active.favorited ?? false} />
          </div>
        )}
      </div>

      {count > 1 && (
        <>
          <button
            type="button"
            aria-label={strings.home.heroPrevious}
            onClick={prev}
            className="absolute left-3 top-1/2 z-20 flex h-10 w-10 -translate-y-1/2 items-center justify-center hero-action rounded-full border text-on-media backdrop-blur-md transition md:-left-5"
          >
            <ChevronLeft className="h-5 w-5" aria-hidden="true" />
          </button>
          <button
            type="button"
            aria-label={strings.home.heroNext}
            onClick={next}
            className="absolute right-3 top-1/2 z-20 flex h-10 w-10 -translate-y-1/2 items-center justify-center hero-action rounded-full border text-on-media backdrop-blur-md transition md:-right-5"
          >
            <ChevronRight className="h-5 w-5" aria-hidden="true" />
          </button>
          <div className="absolute inset-x-0 bottom-4 z-20 flex items-center justify-center gap-1.5">
            {slides.map((slide, dotIndex) => (
              <button
                key={slide.id}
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
