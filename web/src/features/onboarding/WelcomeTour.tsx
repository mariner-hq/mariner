import { useEffect } from "react";
import { createPortal } from "react-dom";
import { ArrowLeft, ArrowRight } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { TourIllustration } from "./components/TourIllustration";
import { useTourSteps, useWelcomeTour, type WelcomeTourState } from "./hooks/use-welcome-tour";
import { TOUR_STEPS } from "./lib/tour-steps";

/**
 * Static illustrations work even before the first library scan.
 */
export function WelcomeTour({ profileId }: { profileId: string }) {
  const tour = useWelcomeTour(profileId);
  if (tour.saveError) {
    return (
      <div role="status" className="flex flex-wrap items-center gap-2 text-body-sm text-on-surface">
        {strings.tour.saveError}
        <Button size="sm" variant="ghost" onClick={tour.finish}>{strings.error.retry}</Button>
      </div>
    );
  }
  return tour.active ? <TourDialog {...tour} /> : null;
}

/** Manual Help is local to the current shell and never changes first-run preferences. */
export function TourReplay({ onClose }: { onClose: () => void }) {
  const steps = useTourSteps();
  return <TourDialog {...steps} finish={onClose} />;
}

function TourDialog({ stepIndex, stepCount, next, back, finish }: Omit<WelcomeTourState, "active" | "saveError">) {
  const step = TOUR_STEPS[stepIndex];

  // Arrow keys drive the steps; Dialog owns the focus trap and Escape.
  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      // Keep the shell's search shortcut from navigating away during Help.
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        event.stopPropagation();
        return;
      }
      const rtl = document.documentElement.dir === "rtl";
      if (event.key === (rtl ? "ArrowLeft" : "ArrowRight")) {
        event.preventDefault();
        if (stepIndex < stepCount - 1) next();
        else finish();
      } else if (event.key === (rtl ? "ArrowRight" : "ArrowLeft")) {
        event.preventDefault();
        back();
      }
    }
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [stepIndex, stepCount, next, back, finish]);

  const isLast = stepIndex === stepCount - 1;

  // Portal to the body so the overlay is a true full-viewport layer, not bounded
  // by a page/scroll container's containing block.
  return createPortal(
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) finish();
      }}
      title={strings.tour.title}
      className="max-w-2xl p-5 sm:p-7"
    >
      <div className="tour-stage">
        <div aria-live="polite">
          <h3 className="text-headline-md font-bold tracking-tight text-on-surface">{step.title}</h3>
          <p className="mt-2 text-body-lg text-on-surface-variant">{step.body}</p>
        </div>
        <div className="tour-art"><TourIllustration variant={step.key} /></div>
      </div>
      <div className="mt-5 flex items-center justify-between gap-3 border-t chrome-border pt-5">
        <div className="hidden items-center gap-1.5 sm:flex" aria-hidden="true">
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
              <ArrowLeft className="h-4 w-4 rtl:rotate-180" aria-hidden="true" />
              {strings.tour.back}
            </Button>
          )}
          <Button variant="accent" size="sm" className="gap-1.5" onClick={isLast ? finish : next}>
            {isLast ? strings.tour.done : strings.tour.next}
            <ArrowRight className="h-4 w-4 rtl:rotate-180" aria-hidden="true" />
          </Button>
        </div>
      </div>
    </Dialog>,
    document.body,
  );
}
