import { useEffect } from "react";
import { createPortal } from "react-dom";
import { ArrowLeft, ArrowRight } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { TourIllustration } from "./components/TourIllustration";
import { useWelcomeTour } from "./hooks/use-welcome-tour";
import { TOUR_STEPS } from "./lib/tour-steps";

/**
 * First-run guided tour: a self-contained walkthrough of mock UI. It renders
 * its own illustrations rather than anchoring to live elements, so it works on
 * any home state (including an empty library) and never fights the app's
 * layout. Completion is stored per account.
 */
export function WelcomeTour() {
  const { active, stepIndex, stepCount, saveError, next, back, finish } = useWelcomeTour();
  const step = TOUR_STEPS[stepIndex];

  // Arrow keys drive the steps; Dialog owns the focus trap and Escape.
  useEffect(() => {
    if (!active) return;
    function onKey(event: KeyboardEvent) {
      if (event.key === "ArrowRight") {
        event.preventDefault();
        if (stepIndex < stepCount - 1) next();
        else finish();
      } else if (event.key === "ArrowLeft") {
        event.preventDefault();
        back();
      }
    }
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [active, stepIndex, stepCount, next, back, finish]);

  if (!active) return null;

  const isLast = stepIndex === stepCount - 1;

  // Portal to the body so the overlay is a true full-viewport layer — it must
  // not be bounded by a page/scroll container's containing block.
  return createPortal(
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) finish();
      }}
      title={strings.tour.title}
      className="max-w-2xl p-6"
    >
      <TourIllustration variant={step.key} />
      <h3 className="mt-4 text-headline-md font-headline-md text-on-surface">{step.title}</h3>
      <p className="mt-1.5 text-body-md text-on-surface-variant">{step.body}</p>
      {saveError && (
        <p role="alert" className="mt-2 text-xs text-error">
          {strings.tour.saveError}
        </p>
      )}

      <div className="mt-5 flex items-center justify-between gap-3">
        <div className="flex items-center gap-1.5" aria-hidden="true">
          {Array.from({ length: stepCount }, (_, dotIndex) => (
            <span
              key={dotIndex}
              className={cn(
                "h-1.5 rounded-full transition-all",
                dotIndex === stepIndex ? "w-6 bg-accent-sea-glass" : "w-1.5 bg-surface-container-highest",
              )}
            />
          ))}
        </div>
        <p className="sr-only" role="status" aria-live="polite">
          {strings.tour.stepOf(stepIndex + 1, stepCount)}
        </p>
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={finish}
            className="text-body-md text-on-surface-variant transition-colors hover:text-on-surface"
          >
            {strings.tour.skip}
          </button>
          {stepIndex > 0 && (
            <Button variant="ghost" size="sm" className="gap-1.5" onClick={back}>
              <ArrowLeft className="h-4 w-4" aria-hidden="true" />
              {strings.tour.back}
            </Button>
          )}
          <Button variant="accent" size="sm" className="gap-1.5" onClick={isLast ? finish : next}>
            {isLast ? strings.tour.done : strings.tour.next}
            <ArrowRight className="h-4 w-4" aria-hidden="true" />
          </Button>
        </div>
      </div>
    </Dialog>,
    document.body,
  );
}
