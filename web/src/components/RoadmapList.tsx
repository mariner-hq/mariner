import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { Skeleton } from "@/components/ui/Skeleton";
import { useRoadmapReleases } from "@/hooks/use-meta";
import { formatDate } from "@/lib/format";
import { strings } from "@/lib/strings";

/** Change-kind → badge tone. `as const` keeps each value a literal so the
 *  `Badge` variant prop stays type-checked. */
const KIND_BADGE = {
  added: "accent",
  improved: "default",
  fixed: "warning",
} as const;

/** Placeholder releases while the feed loads — same card rhythm as the list. */
function RoadmapSkeleton() {
  return (
    <div className="space-y-4" aria-hidden="true">
      {Array.from({ length: 2 }).map((_, release) => (
        // eslint-disable-next-line react/no-array-index-key -- static skeleton positions
        <div key={release} className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
          <div className="flex items-center gap-3">
            <Skeleton className="h-5 w-20 rounded-full" />
            <Skeleton className="h-6 w-40" />
          </div>
          <div className="mt-4 space-y-2">
            {Array.from({ length: 3 }).map((__, line) => (
              // eslint-disable-next-line react/no-array-index-key -- static skeleton positions
              <Skeleton key={line} className="h-4 w-3/4" />
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}

/** The roadmap/changelog release list — shared by the full Roadmap page and
 *  the admin ComingSoon panel's modal so the two surfaces never drift. */
export function RoadmapList() {
  const { data: releases, isLoading, isError, refetch } = useRoadmapReleases();

  if (isLoading) return <RoadmapSkeleton />;

  if (isError) {
    return (
      <ErrorState
        role="status"
        title={strings.roadmap.loadError}
        action={
          <Button variant="outline" size="sm" onClick={() => void refetch()}>
            {strings.roadmap.retry}
          </Button>
        }
      />
    );
  }

  const entries = releases ?? [];
  if (entries.length === 0) {
    return <p className="text-body-md text-on-surface-variant">{strings.roadmap.empty}</p>;
  }

  return (
    <div className="space-y-4">
      {entries.map((release, index) => (
        <section key={release.version} className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
            <Badge variant="accent">{strings.roadmap.version(release.version)}</Badge>
            {index === 0 && <Badge variant="default">{strings.roadmap.latest}</Badge>}
            <h2 className="text-headline-md font-headline-md text-on-surface">{release.title}</h2>
            <span className="text-label-md text-on-surface-variant">
              {strings.roadmap.released(formatDate(release.releasedAt))}
            </span>
          </div>
          <ul className="mt-3 space-y-2">
            {release.changes.map((change) => (
              <li key={change.id} className="flex items-start gap-2 text-sm text-on-surface-variant">
                <Badge variant={KIND_BADGE[change.kind]} className="mt-0.5 shrink-0">
                  {strings.roadmap.kindLabels[change.kind]}
                </Badge>
                <span>{change.text}</span>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </div>
  );
}
