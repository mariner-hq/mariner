import { Skeleton } from "@/components/ui/Skeleton";

/** Loading mirror of `DetailHero` — one source of truth so the item/show/
 *  season pages' skeletons can't drift from the hero layout (or each other). */
export function DetailHeroSkeleton({
  chips = false,
  actions = 1,
  body = false,
  posterGrid = 0,
}: {
  /** Genre-chip row (item page only). */
  chips?: boolean;
  /** Action-button placeholders (play/favorite…). */
  actions?: number;
  /** Content grid below the hero (item page: overview + sidebar). */
  body?: boolean;
  /** Poster-card placeholders under the hero (show/season pages). */
  posterGrid?: number;
}) {
  return (
    <div className="pb-8">
      <div className="relative -mx-gutter-mobile h-72 overflow-hidden md:-mx-gutter-desktop md:h-96">
        <Skeleton className="h-full w-full" />
      </div>
      <div className="relative z-10 -mt-24 flex flex-col gap-6 md:-mt-28 md:flex-row md:items-end">
        <Skeleton className="h-56 w-40 shrink-0 rounded-xl md:h-64 md:w-44" />
        <div className="min-w-0 flex-1 space-y-3">
          <Skeleton className="h-10 w-64" />
          <Skeleton className="h-5 w-48" />
          {chips && (
            <div className="flex gap-2">
              <Skeleton className="h-6 w-16 rounded-full" />
              <Skeleton className="h-6 w-20 rounded-full" />
            </div>
          )}
          {actions > 0 && (
            <div className="flex gap-3">
              {Array.from({ length: actions }, (_, i) => (
                <Skeleton key={i} className="h-10 w-28 rounded-md" />
              ))}
            </div>
          )}
        </div>
      </div>
      {body && (
        <div className="mt-10 grid gap-10 md:grid-cols-3">
          <div className="space-y-4 md:col-span-2">
            <Skeleton className="h-4 w-full" />
            <Skeleton className="h-4 w-5/6" />
            <Skeleton className="h-4 w-4/6" />
          </div>
          <Skeleton className="h-32 w-full" />
        </div>
      )}
      {posterGrid > 0 && (
        <div className="mt-10 grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4">
          {Array.from({ length: posterGrid }, (_, i) => (
            <Skeleton key={i} className="aspect-2/3 w-full" />
          ))}
        </div>
      )}
    </div>
  );
}
