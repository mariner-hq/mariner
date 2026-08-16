import { RoadmapList } from "@/components/RoadmapList";
import { strings } from "@/lib/strings";

/** Roadmap & changelog (15). */
export function RoadmapPage() {
  return (
    <div className="mx-auto max-w-2xl py-4">
      <div className="mb-8 border-b border-outline-variant/30 pb-4">
        <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{strings.roadmap.title}</h1>
        <p className="mt-2 text-body-md text-on-surface-variant">{strings.roadmap.body}</p>
      </div>
      <RoadmapList />
    </div>
  );
}
