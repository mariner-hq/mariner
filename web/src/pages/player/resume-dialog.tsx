import { memo } from "react";
import { Play, RotateCcw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { formatTime } from "@/lib/format";
import { strings } from "@/lib/strings";

export interface ResumeDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  resumeAt: number;
  onResume: () => void;
  onRestart: () => void;
}

/** Welcome-back resume prompt (07 resume dialog). */
export const ResumeDialog = memo(function ResumeDialog({ open, onOpenChange, resumeAt, onResume, onRestart }: ResumeDialogProps) {
  // One formatted string shared by the description and the button label.
  const resumeLabel = strings.player.resumeFrom(formatTime(resumeAt));
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={strings.player.resumeTitle} description={strings.player.resumeBody}>
      <p className="text-body-md text-on-surface-variant">{resumeLabel}</p>
      <div className="mt-6 flex flex-col gap-2.5">
        <Button variant="accent" className="w-full gap-2" onClick={onResume}>
          <Play className="h-4 w-4 fill-current" aria-hidden="true" />
          {resumeLabel}
        </Button>
        <Button variant="ghost" className="w-full gap-2" onClick={onRestart}>
          <RotateCcw className="h-4 w-4" aria-hidden="true" />
          {strings.player.restart}
        </Button>
      </div>
    </Dialog>
  );
});
