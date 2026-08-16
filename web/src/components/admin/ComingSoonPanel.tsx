import { useState } from "react";
import { EmptyState } from "@/components/ui/EmptyState";
import { Dialog } from "@/components/ui/Dialog";
import { Button } from "@/components/ui/Button";
import { RoadmapList } from "@/components/RoadmapList";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/**
 * Honest deferral panel for admin destinations whose feature was never built.
 *
 * Replaces every fake timer / local-state wizard (import, sync, requests,
 * bandwidth, power, screen-time): a real "not available in this build" state
 * with one CTA to the roadmap — never fabricated rows or progress. The roadmap
 * opens in a modal (not a page) so the admin stays in context. Renders through
 * the shared `EmptyState` so it looks identical to a regular empty state; only
 * the message differs.
 */
export function ComingSoonPanel({ className }: { className?: string }) {
  const [roadmapOpen, setRoadmapOpen] = useState(false);
  return (
    <>
      <EmptyState
        className={cn(className)}
        title={strings.admin.comingSoon.title}
        body={strings.admin.comingSoon.body}
        action={
          <Button variant="outline" onClick={() => setRoadmapOpen(true)}>
            {strings.admin.comingSoon.roadmap}
          </Button>
        }
      />
      <Dialog
        open={roadmapOpen}
        onOpenChange={setRoadmapOpen}
        className="max-w-xl"
        title={strings.roadmap.title}
        description={strings.roadmap.body}
      >
        <div className="max-h-[60vh] overflow-y-auto pr-1">
          <RoadmapList />
        </div>
      </Dialog>
    </>
  );
}
