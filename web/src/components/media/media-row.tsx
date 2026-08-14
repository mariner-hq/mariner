import type { components } from "@/types/api";
import { ContinueWatchingCard } from "@/components/media/continue-watching-card";
import { PosterCard } from "@/components/media/poster-card";
import { cn } from "@/lib/utils";

type ItemResponse = components["schemas"]["ItemResponse"];

export interface MediaRowProps {
  title: string;
  items: ItemResponse[];
  /** Per-item watched fraction keyed by item id. */
  progress?: Record<string, number>;
  onSelect?: (id: string) => void;
  /** Optional play action — renders the hover play button on each card. */
  onPlay?: (id: string) => void;
  /** `wide` renders 16:9 continue-watching cards (P3.3); `poster` is the
   *  default portrait grid card. */
  variant?: "poster" | "wide";
  className?: string;
}

/** Horizontal scroll strip with edge fade (design-system.md §5/§11). */
export function MediaRow({ title, items, progress, onSelect, onPlay, variant = "poster", className }: MediaRowProps) {
  return (
    <section className={cn("space-y-3", className)}>
      <h2 className="text-headline-md font-headline-md text-on-surface">{title}</h2>
      <div className="relative">
        <div className="scrollbar-hidden -mx-1 flex snap-x gap-4 overflow-x-auto px-1 pb-2">
          {items.map((item) =>
            variant === "wide" ? (
              <div key={item.id} className="w-72 shrink-0 snap-start sm:w-96">
                <ContinueWatchingCard
                  item={item}
                  progress={progress?.[item.id]}
                  onClick={onSelect ? () => onSelect(item.id) : undefined}
                  onPlay={onPlay ? () => onPlay(item.id) : undefined}
                />
              </div>
            ) : (
              <div key={item.id} className="w-36 shrink-0 snap-start sm:w-40">
                <PosterCard
                  item={item}
                  progress={progress?.[item.id]}
                  onClick={onSelect ? () => onSelect(item.id) : undefined}
                  onPlay={onPlay ? () => onPlay(item.id) : undefined}
                />
              </div>
            ),
          )}
        </div>
        <div className="pointer-events-none absolute inset-y-0 left-0 w-6 bg-linear-to-r from-background to-transparent" />
        <div className="pointer-events-none absolute inset-y-0 right-0 w-6 bg-linear-to-l from-background to-transparent" />
      </div>
    </section>
  );
}
