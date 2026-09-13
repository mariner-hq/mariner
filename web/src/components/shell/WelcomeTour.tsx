import { useState } from "react";
import { createPortal } from "react-dom";
import { ArrowRight, Compass, Search, Users } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

const STEPS = [
  { icon: Compass, title: strings.tour.step1 },
  { icon: Search, title: strings.tour.step2 },
  { icon: Users, title: strings.tour.step3 },
] as const;

/** First-visit tour overlay. Portalled to the body so it is a true
 *  full-viewport layer regardless of the page it is mounted from. */
export function WelcomeTour({ onDismiss }: { onDismiss: () => void }) {
  const [index, setIndex] = useState(0);
  const step = STEPS[index];
  const Icon = step.icon;

  return createPortal(
    <Dialog open onOpenChange={(open) => { if (!open) onDismiss(); }} title={strings.tour.title} className="max-w-lg p-8">
      <p className="mt-1 text-body-lg text-on-surface-variant">{strings.tour.body}</p>
      <div className="mt-6 flex items-center gap-5">
        <div className="flex h-16 w-16 shrink-0 items-center justify-center rounded-full bg-accent-sea-glass/15 text-accent-sea-glass">
          <Icon className="h-8 w-8" aria-hidden="true" />
        </div>
        <p className="text-headline-lg font-headline-lg text-on-surface">{step.title}</p>
      </div>
      <div className="mt-5 flex items-center gap-1.5">
        {STEPS.map((_, dotIndex) => (
          <button
            key={dotIndex}
            type="button"
            aria-label={STEPS[dotIndex].title}
            aria-current={dotIndex === index ? "step" : undefined}
            onClick={() => setIndex(dotIndex)}
            className={cn(
              "h-1.5 w-8 rounded-full transition-colors",
              dotIndex === index
                ? "bg-accent-sea-glass"
                : "bg-surface-container-highest hover:bg-surface-container-highest/70",
            )}
          />
        ))}
      </div>
      <div className="mt-8 flex items-center justify-between">
        <button type="button" onClick={onDismiss} className="text-body-md text-on-surface-variant transition-colors hover:text-on-surface">
          {strings.tour.skip}
        </button>
        <Button
          variant="accent"
          size="lg"
          className="gap-2"
          onClick={() => (index < STEPS.length - 1 ? setIndex(index + 1) : onDismiss())}
        >
          {index < STEPS.length - 1 ? strings.setup.continue : strings.tour.gotIt}
          <ArrowRight className="h-4 w-4" aria-hidden="true" />
        </Button>
      </div>
    </Dialog>,
    document.body,
  );
}
