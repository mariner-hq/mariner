import { cn } from "@/lib/utils";

/** Skeleton grid matching the standard poster grids — the loading face every
 *  browse surface shares (library, search, genre, person, favorites), so no
 *  page flashes a spinner or empty state while its items are in flight. */
export function PosterGridSkeleton({
  count = 10,
  heading = false,
  className,
}: {
  count?: number;
  heading?: boolean;
  className?: string;
}) {
  return (
    <div className={cn("mt-8", className)}>
      {heading && <div className="h-8 w-48 animate-pulse rounded bg-surface-container-high" />}
      <div className="mt-6 grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
        {Array.from({ length: count }).map((_, index) => (
          // eslint-disable-next-line react/no-array-index-key -- static skeleton positions
<div key={index} className="space-y-2">
            <div className="aspect-2/3 animate-pulse rounded-xl bg-surface-container-high" />
            <div className="h-4 w-3/4 animate-pulse rounded bg-surface-container-high" />
            <div className="h-3 w-1/2 animate-pulse rounded bg-surface-container-high" />
          </div>
        ))}
      </div>
    </div>
  );
}
