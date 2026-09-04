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

/** Seconds each slide stays in the spotlight before auto-advancing. */
const AUTOPLAY_MS = 10_000;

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
  /** Movie/music entries are directly playable; whole TV shows are not.
   *  Only playable slides carry a favorite heart (shows aren't favoritable —
   *  the favorites API is item-level). */
  playable: boolean;
  /** Item-level favorite state — only meaningful on playable slides. */
  favorited?: boolean;
}

export interface CinemaHeroProps {
  slides: CinemaHeroSlide[];
  /** Open the active slide's detail page. */
  onOpen: (slide: CinemaHeroSlide) => void;
  /** Start playback — only reachable for playable slides. */
  onPlay: (slide: CinemaHeroSlide) => void;
}

/** One slide's artwork layer. The panel is much wider than it is tall and the
 *  featured pool is not guaranteed to be exactly 16:9, so the art always
 *  STRETCHES to fill the panel (`object-fill`) — the same treatment the
 *  detail-page hero gives its backdrop wash. Stretching shows the whole image
 *  edge-to-edge at any ratio; `object-cover` would zoom it into a random crop
 *  band and `object-contain` would leave dead space on either side.
 *
 *  Art loads `eager` + `decoding="sync"`: the hero is the first thing above
 *  the fold (lazy gains nothing), and Chromium can leave lazy/async-decoded
 *  images inside these overflow-hidden layers unpainted — a black frame that
 *  only a full repaint (a refresh) clears. Same rationale as the horizontal
 *  strips' `eager` art (MediaRow/PosterCard). */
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

/** Icon-only favorite toggle for the active slide — mirrors the corner heart
 *  on poster cards. Reads the optimistically-updated item-detail cache when
 *  present (a favorite made on the detail page shows instantly); otherwise
 *  the mutation's settle invalidates the home feed, which refreshes the
 *  slide's server state. */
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
      className="flex h-10 w-10 items-center justify-center rounded-full border border-white/15 bg-black/50 text-on-surface shadow-lg backdrop-blur-md transition-colors hover:border-white/25 hover:bg-black/70 hover:text-accent-sea-glass disabled:opacity-60"
    >
      <Heart className={cn("h-5 w-5", isFavorited && "fill-current text-accent-sea-glass")} aria-hidden="true" />
    </button>
  );
}

/** Single-feature cinema carousel — the home hero (design-system §11.2):
 *  backdrop art with scrims, floating chevrons, and pill dots. Auto-advances
 *  endlessly (10s per slide), pausing while the pointer hovers the carousel
 *  or keyboard focus is inside it, and never for reduced-motion users. */
export function CinemaHero({ slides, onOpen, onPlay }: CinemaHeroProps) {
  const [index, setIndex] = useState(0);
  const [paused, setPaused] = useState(false);
  const setHoveredSrc = useSetPosterHover();
  const count = slides.length;

  // Auto-advance. The interval restarts on every index change — manual or
  // automatic — so the next tick is always a full 10s away and a manual
  // choice is never overridden a moment later.
  useEffect(() => {
    if (count <= 1 || paused) return undefined;
    if (typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      return undefined;
    }
    const id = window.setInterval(() => setIndex((current) => (current + 1) % count), AUTOPLAY_MS);
    return () => window.clearInterval(id);
  }, [count, paused, index]);

  if (count === 0) return null;
  // Clamp defensively: a slide list that shrinks between renders must not
  // leave the carousel pointing past the end.
  const safeIndex = Math.min(index, count - 1);
  const active = slides[safeIndex];
  const showSlide = (target: number) => setIndex(Math.min(target, count - 1));
  const prev = () => setIndex((current) => (current - 1 + count) % count);
  const next = () => setIndex((current) => (current + 1) % count);

  return (
    // Hover/focus pauses the auto-advance so no slide is yanked away while
    // the user is reading it (calm by default — design-system §8).
    <div
      className="relative"
      onMouseEnter={() => setPaused(true)}
      onMouseLeave={() => setPaused(false)}
      onFocus={() => setPaused(true)}
      onBlur={() => setPaused(false)}
    >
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
          <SlideArtwork artUrl={active.artUrl} />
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

        {/* Quick favorite — the "see it now, get back to it later" affordance.
            Keyed by slide so each spotlight starts from its own server state. */}
        {active.playable && (
          <div className="absolute right-4 top-4 z-20">
            <SlideFavorite key={active.id} itemId={active.id} favorited={active.favorited ?? false} />
          </div>
        )}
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
