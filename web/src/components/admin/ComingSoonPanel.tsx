import { useState } from "react";
import { EmptyState } from "@/components/ui/EmptyState";
import { Dialog } from "@/components/ui/Dialog";
import { Button } from "@/components/ui/Button";
import { RoadmapList } from "@/components/RoadmapList";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/**
 * Honest "not available in this build" state with one CTA to the roadmap —
 * never fabricated rows or progress. The roadmap opens in a modal so the admin
 * stays in context.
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
        <div className="max-h-dialog overflow-y-auto pr-1">
          <RoadmapList />
        </div>
      </Dialog>
    </>
  );
}
