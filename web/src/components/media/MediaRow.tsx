import { Children, useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import type { components } from "@/types/api";
import { ContinueWatchingCard } from "@/components/media/ContinueWatchingCard";
import { PosterCard, type PosterCardData } from "@/components/media/PosterCard";
import { entryId, entryItem, entryPosterCard, isTvEntry, type LibraryItemResponse } from "@/lib/library-item";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

type ItemResponse = components["schemas"]["ItemResponse"];

/** What a row card can be: a playable `ItemResponse` or a tagged home entry
 *  (which may be a whole show). */
export type MediaRowItem = ItemResponse | LibraryItemResponse;

/** Narrow by the `kind` discriminator — `ItemResponse` never carries `kind`. */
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
  /** Whole-card selection: receives the entry id and whether it is a whole show. */
  onSelect?: (id: string, isShow: boolean) => void;
  /** Optional play action — hover play button; hidden for whole-show entries. */
  onPlay?: (id: string) => void;
  variant?: "poster" | "wide";
  aspect?: string;
  className?: string;
}

/** Horizontal scroll strip with edge fades; the track's padding equals the fade
 *  width, so at rest no card sits under a fade. Arrows show only while scrollable. */
function MediaScroller({ children }: { children: ReactNode }) {
  const trackRef = useRef<HTMLDivElement>(null);
  const [canLeft, setCanLeft] = useState(false);
  const [canRight, setCanRight] = useState(false);
  // Listener effects only track the item COUNT — a fresh `children` identity
  // every render would re-attach the scroll/resize/observer trio for nothing.
  const itemCount = Children.count(children);

  const measure = useCallback(() => {
    const el = trackRef.current;
    if (!el) return;
    const { scrollLeft, scrollWidth, clientWidth } = el;
    // Epsilon so sub-pixel rounding at the ends doesn't keep a dead arrow alive.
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
    // Re-measure on any container resize — layout shifts don't fire scroll or
    // resize. jsdom has no ResizeObserver, hence the guard (tests).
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
      <div className="pointer-events-none absolute inset-y-0 left-0 w-6 bg-linear-to-r from-background to-transparent md:w-8" />
      <div className="pointer-events-none absolute inset-y-0 right-0 w-6 bg-linear-to-l from-background to-transparent md:w-8" />
      {canLeft && (
        <button
          type="button"
          aria-label={strings.common.scrollLeft}
          onClick={() => scrollByPage(-1)}
          className="absolute left-1 top-1/2 z-20 hidden h-10 w-10 -translate-y-1/2 items-center justify-center hero-action rounded-full border text-on-media opacity-90 shadow-lg backdrop-blur-md transition md:flex"
        >
          <ChevronLeft className="h-5 w-5" aria-hidden="true" />
        </button>
      )}
      {canRight && (
        <button
          type="button"
          aria-label={strings.common.scrollRight}
          onClick={() => scrollByPage(1)}
          className="absolute right-1 top-1/2 z-20 hidden h-10 w-10 -translate-y-1/2 items-center justify-center hero-action rounded-full border text-on-media opacity-90 shadow-lg backdrop-blur-md transition md:flex"
        >
          <ChevronRight className="h-5 w-5" aria-hidden="true" />
        </button>
      )}
    </div>
  );
}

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
  // The wide variant is file-level only — every item is a playable item, never a
  // whole-show tag; filter drops a stray tagged entry instead of asserting it.
  if (variant === "wide") {
    const playable = items.filter((item): item is ItemResponse => !isLibraryEntry(item));
    return (
      <section className={cn("space-y-3", className)}>
        <h2 className="text-label-md uppercase tracking-widest text-on-surface-variant">{title}</h2>
        <MediaScroller>
          {playable.map((item) => (
            <div key={item.id} className="row-card shrink-0 snap-start">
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
          // Normalize a tagged entry or a raw playable item onto the card surface.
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
