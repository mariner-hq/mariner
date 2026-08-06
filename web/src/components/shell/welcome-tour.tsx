import { useState } from "react";
import { ArrowRight, Compass, Search, Users } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

const STEPS = [
  { icon: Compass, title: strings.tour.step1 },
  { icon: Search, title: strings.tour.step2 },
  { icon: Users, title: strings.tour.step3 },
] as const;

/** First-visit guided tour overlay on the shell (15). */
export function WelcomeTour({ onDismiss }: { onDismiss: () => void }) {
  const [index, setIndex] = useState(0);
  const step = STEPS[index];
  const Icon = step.icon;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-overlay-scrim/80 p-4 backdrop-blur-[2px]">
      <div className="w-full max-w-sm rounded-xl border border-outline-variant bg-surface-container-high p-6 shadow-2xl">
        <div className="flex h-14 w-14 items-center justify-center rounded-full bg-accent-sea-glass/15 text-accent-sea-glass">
          <Icon className="h-7 w-7" aria-hidden="true" />
        </div>
        <h2 className="mt-4 text-headline-md font-headline-md text-on-surface">{strings.tour.title}</h2>
        <p className="mt-1 text-body-md text-on-surface-variant">{strings.tour.body}</p>
        <p className="mt-5 text-headline-lg font-headline-lg text-on-surface">{step.title}</p>
        <div className="mt-4 flex gap-1.5">
          {STEPS.map((_, dotIndex) => (
            <span
              key={dotIndex}
              className={cn("h-1.5 w-6 rounded-full", dotIndex === index ? "bg-accent-sea-glass" : "bg-surface-container-highest")}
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
      </div>
    </div>
  );
}
