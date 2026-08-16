import { Badge } from "@/components/ui/Badge";
import { useRoadmapReleases } from "@/hooks/use-meta";
import { strings } from "@/lib/strings";

/** The roadmap/changelog release list — shared by the full Roadmap page and
 *  the admin ComingSoon panel's modal so the two surfaces never drift. */
export function RoadmapList() {
  const { data: releases = [] } = useRoadmapReleases();
  return (
    <div className="space-y-4">
      {releases.map((release) => (
        <section key={release.version} className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
          <div className="flex items-center gap-3">
            <Badge variant="accent">{strings.roadmap.version(release.version)}</Badge>
            <h2 className="text-headline-md font-headline-md text-on-surface">{release.title}</h2>
          </div>
          <ul className="mt-3 space-y-2">
            {release.items.map((item) => (
              <li key={item} className="flex items-start gap-2 text-sm text-on-surface-variant">
                <span className="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-accent-sea-glass" aria-hidden="true" />
                {item}
              </li>
            ))}
          </ul>
        </section>
      ))}
    </div>
  );
}
