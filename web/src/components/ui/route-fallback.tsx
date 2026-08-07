import { Skeleton } from "@/components/ui/skeleton";
import { POSTER_ASPECTS } from "@/lib/constants";

/** Suspense fallback while a lazy route chunk loads (ADR-033 §8).
 *  Skeletons, never spinners (design-system.md §8). */
export function RouteFallback() {
  return (
    <div className="space-y-8 py-4" aria-busy="true" role="status">
      <div className="space-y-2">
        <Skeleton className="h-8 w-56" />
        <Skeleton className="h-4 w-80" />
      </div>
      <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 md:grid-cols-4 xl:grid-cols-5">
        {Array.from({ length: 8 }, (_, index) => (
          <Skeleton key={index} className={`${POSTER_ASPECTS.movie} w-full rounded-lg`} />
        ))}
      </div>
    </div>
  );
}
