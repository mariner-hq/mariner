import { Children, useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import type { components } from "@/types/api";
import { ContinueWatchingCard } from "@/components/media/ContinueWatchingCard";
import { PosterCard, type PosterCardData } from "@/components/media/PosterCard";
import { entryId, entryItem, entryPosterCard, isTvEntry, type LibraryItemResponse } from "@/lib/library-item";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

type ItemResponse = components["schemas"]["ItemResponse"];

/** What a row card can be: a playable `ItemResponse` (continue-watching, movie/
 *  music rows) or a tagged home `LibraryItemResponse` (which may be a whole TV
 *  show — home's recently-added row features shows, never episodes). */
export type MediaRowItem = ItemResponse | LibraryItemResponse;

/** Narrow a row item to the tagged browse entry — the `kind` discriminator
 *  (`ItemResponse` never carries `kind`), never field sniffing (ADR-066). */
function isLibraryEntry(item: MediaRowItem): item is LibraryItemResponse {
  return "kind" in item;
}

export interface MediaRowProps {
  title: string;
  items: MediaRowItem[];
  /** Per-item watched fraction keyed by item id (continue-watching only). */
  progress?: Record<string, number>;
  /** Per-item context line (wide variant) — the up-next rail's `Show · S2E5`. */
  context?: Record<string, string>;
  /** Whole-card selection: receives the entry id and whether it is a whole TV
   *  show (so the caller can route to /show vs /item). */
  onSelect?: (id: string, isShow: boolean) => void;
  /** Optional play action — renders the hover play button on each card. Only
   *  meaningful for playable items; hidden for whole-show entries. */
  onPlay?: (id: string) => void;
  variant?: "poster" | "wide";
  /** Force one poster aspect on every card (e.g. a mixed movie/episode rail
   *  that wants a uniform 2:3 look — favorites). Passed straight to PosterCard. */
  aspect?: string;
  className?: string;
}

/** Horizontal scroll strip with edge fades and paging arrows
 *  (design-system.md §5/§11). The track's inline padding equals the fade
 *  width, so at rest no full card ever sits under a fade — the gradient
 *  lives in the gutters and only kisses the partially-visible next card
 *  mid-scroll. The arrows appear only while the strip can actually scroll
 *  in that direction (the affordance is real, never decorative). */
function MediaScroller({ children }: { children: ReactNode }) {
  const trackRef = useRef<HTMLDivElement>(null);
  const [canLeft, setCanLeft] = useState(false);
  const [canRight, setCanRight] = useState(false);
  // Items appear/disappear with the data (a row mounts with its items), so
  // listener re-subscription only needs to track the item COUNT — a fresh
  // `children` value every render would tear down and re-attach the
  // scroll/resize/ResizeObserver trio on every parent render for nothing.
  const itemCount = Children.count(children);

  const measure = useCallback(() => {
    const el = trackRef.current;
    if (!el) return;
    const { scrollLeft, scrollWidth, clientWidth } = el;
    // A small epsilon so sub-pixel rounding at the ends doesn't keep an arrow
    // alive that can't move anywhere.
    const left = scrollLeft > 4;
    const right = scrollLeft + clientWidth < scrollWidth - 4;
    setCanLeft((previous) => (previous === left ? previous : left));
    setCanRight((previous) => (previous === right ? previous : right));
  }, []);

  useEffect(() => {
    const el = trackRef.current;
    if (!el) return;
    measure();
    el.addEventListener("scroll", measure, { passive: true });
    window.addEventListener("resize", measure);
    // Re-measure when the container resizes for any reason (font scaling,
    // rail collapse, …) — scroll/resize events don't cover width changes
    // from layout shifts. jsdom has no ResizeObserver (tests) — optional.
    if (typeof ResizeObserver !== "undefined") {
      const observer = new ResizeObserver(measure);
      observer.observe(el);
      return () => {
        observer.disconnect();
        el.removeEventListener("scroll", measure);
        window.removeEventListener("resize", measure);
      };
    }
    return () => {
      el.removeEventListener("scroll", measure);
      window.removeEventListener("resize", measure);
    };
  }, [measure, itemCount]);

  const scrollByPage = (direction: -1 | 1) => {
    const el = trackRef.current;
    if (!el) return;
    const reduced =
      typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    el.scrollBy({
      left: direction * Math.max(el.clientWidth * 0.8, 320),
      behavior: reduced ? "auto" : "smooth",
    });
  };

  return (
    <div className="relative">
      <div
        ref={trackRef}
        className="scrollbar-hidden flex snap-x gap-4 overflow-x-auto px-6 pb-2 scroll-px-6 md:px-8 md:scroll-px-8"
      >
        {children}
      </div>
      {/* Edge fades — the gutters are as wide as the fades, so the first/last
          cards stay fully visible (the fade only hints at the next card). */}
      <div className="pointer-events-none absolute inset-y-0 left-0 w-6 bg-linear-to-r from-background to-transparent md:w-8" />
      <div className="pointer-events-none absolute inset-y-0 right-0 w-6 bg-linear-to-l from-background to-transparent md:w-8" />
      {canLeft && (
        <button
          type="button"
          aria-label={strings.common.scrollLeft}
          onClick={() => scrollByPage(-1)}
          className="absolute left-1 top-1/2 z-20 hidden h-10 w-10 -translate-y-1/2 items-center justify-center rounded-full border border-white/15 bg-black/50 text-on-surface opacity-90 shadow-lg backdrop-blur-md transition hover:bg-black/75 md:flex"
        >
          <ChevronLeft className="h-5 w-5" aria-hidden="true" />
        </button>
      )}
      {canRight && (
        <button
          type="button"
          aria-label={strings.common.scrollRight}
          onClick={() => scrollByPage(1)}
          className="absolute right-1 top-1/2 z-20 hidden h-10 w-10 -translate-y-1/2 items-center justify-center rounded-full border border-white/15 bg-black/50 text-on-surface opacity-90 shadow-lg backdrop-blur-md transition hover:bg-black/75 md:flex"
        >
          <ChevronRight className="h-5 w-5" aria-hidden="true" />
        </button>
      )}
    </div>
  );
}

/** Horizontal scroll strip with edge fade (design-system.md §5/§11). */
export function MediaRow({
  title,
  items,
  progress,
  context,
  onSelect,
  onPlay,
  variant = "poster",
  aspect,
  className,
}: MediaRowProps) {
  // The wide (continue-watching) variant is file-level only — every item is a
  // playable media item, never a whole-show tag. Narrow through the guard so
  // a stray tagged entry is dropped instead of type-asserted into an
  // `ItemResponse` (ADR-066).
  if (variant === "wide") {
    const playable = items.filter((item): item is ItemResponse => !isLibraryEntry(item));
    return (
      <section className={cn("space-y-3", className)}>
        <h2 className="text-label-md uppercase tracking-widest text-on-surface-variant">{title}</h2>
        <MediaScroller>
          {playable.map((item) => (
            <div key={item.id} className="w-72 shrink-0 snap-start sm:w-96">
              <ContinueWatchingCard
                item={item}
                progress={progress?.[item.id]}
                context={context?.[item.id]}
                onClick={onSelect ? () => onSelect(item.id, false) : undefined}
                onPlay={onPlay ? () => onPlay(item.id) : undefined}
                eager
              />
            </div>
          ))}
        </MediaScroller>
      </section>
    );
  }

  return (
    <section className={cn("space-y-3", className)}>
      <h2 className="text-label-md uppercase tracking-widest text-on-surface-variant">{title}</h2>
      <MediaScroller>
        {items.map((item) => {
          // Normalize a tagged entry (movie/music → its own item, tv → the
          // show) or a raw playable item onto the poster-card surface.
          const isTagged = isLibraryEntry(item);
          const card: PosterCardData = isTagged ? entryPosterCard(item) : item;
          const id = isTagged ? entryId(item) : item.id;
          const isShow = isTagged && isTvEntry(item);
          const playable = isTagged && !isShow ? entryItem(item) : null;
          const playId = isTagged ? (isShow ? null : (playable?.id ?? id)) : id;
          return (
            <div key={id} className="w-36 shrink-0 snap-start sm:w-40">
              <PosterCard
                item={card}
                aspect={aspect}
                progress={progress?.[id]}
                onClick={onSelect ? () => onSelect(id, isShow) : undefined}
                onPlay={onPlay && playId ? () => onPlay(playId) : undefined}
                eager
              />
            </div>
          );
        })}
      </MediaScroller>
    </section>
  );
}
