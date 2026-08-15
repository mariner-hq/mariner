import { Badge } from "@/components/ui/Badge";
import { useRoadmapReleases } from "@/hooks/use-meta";
import { strings } from "@/lib/strings";

/** Roadmap & changelog (15). */
export function RoadmapPage() {
  const { data: releases = [] } = useRoadmapReleases();
  return (
    <div className="mx-auto max-w-2xl py-4">
      <div className="mb-8 border-b border-outline-variant/30 pb-4">
        <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{strings.roadmap.title}</h1>
        <p className="mt-2 text-body-md text-on-surface-variant">{strings.roadmap.body}</p>
      </div>
      <div className="space-y-6">
        {releases.map((release) => (
          <section key={release.version} className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
            <div className="flex items-center gap-3">
              <Badge variant="accent">{strings.roadmap.version(release.version)}</Badge>
              <h2 className="text-headline-md font-headline-md text-on-surface">{release.title}</h2>
            </div>
            <ul className="mt-4 space-y-2">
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
    </div>
  );
}
