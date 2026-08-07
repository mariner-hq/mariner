import { useState } from "react";
import { ArrowRight, Compass, Search, Users } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

const STEPS = [
  { icon: Compass, title: strings.tour.step1 },
  { icon: Search, title: strings.tour.step2 },
  { icon: Users, title: strings.tour.step3 },
] as const;

/** First-visit guided tour overlay on the shell (15). Built on the Dialog
 *  primitive so it inherits the focus trap, Escape-to-dismiss, and focus
 *  restore. */
export function WelcomeTour({ onDismiss }: { onDismiss: () => void }) {
  const [index, setIndex] = useState(0);
  const step = STEPS[index];
  const Icon = step.icon;

  return (
    <Dialog open onOpenChange={(open) => { if (!open) onDismiss(); }} title={strings.tour.title} className="max-w-sm">
      <p className="mt-1 text-body-md text-on-surface-variant">{strings.tour.body}</p>
      <div className="mt-5 flex items-center gap-4">
        <div className="flex h-14 w-14 shrink-0 items-center justify-center rounded-full bg-accent-sea-glass/15 text-accent-sea-glass">
          <Icon className="h-7 w-7" aria-hidden="true" />
        </div>
        <p className="text-headline-lg font-headline-lg text-on-surface">{step.title}</p>
      </div>
      <div className="mt-4 flex gap-1.5">
        {STEPS.map((_, dotIndex) => (
          <button
            key={dotIndex}
            type="button"
            aria-label={STEPS[dotIndex].title}
            aria-current={dotIndex === index ? "step" : undefined}
            onClick={() => setIndex(dotIndex)}
            className={cn(
              "h-1.5 w-6 rounded-full transition-colors",
              dotIndex === index
                ? "bg-accent-sea-glass"
                : "bg-surface-container-highest hover:bg-surface-container-highest/70",
            )}
          />
        ))}
      </div>
      <div className="mt-6 flex items-center justify-between">
        <button type="button" onClick={onDismiss} className="text-sm text-on-surface-variant transition-colors hover:text-on-surface">
          {strings.tour.skip}
        </button>
        <Button
          variant="accent"
          className="gap-2"
          onClick={() => (index < STEPS.length - 1 ? setIndex(index + 1) : onDismiss())}
        >
          {index < STEPS.length - 1 ? strings.setup.continue : strings.tour.gotIt}
          <ArrowRight className="h-4 w-4" aria-hidden="true" />
        </Button>
      </div>
    </Dialog>
  );
}
