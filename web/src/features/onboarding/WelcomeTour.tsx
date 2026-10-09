import { lazy, Suspense, useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { useModalFocus } from "@/hooks/use-modal-focus";
import { TourSpotlight } from "./components/TourSpotlight";
import { useAnchoredRect } from "./hooks/use-anchored-rect";
import { useTourTarget } from "./hooks/use-tour-target";
import { useWelcomeTour } from "./hooks/use-welcome-tour";
import { TOUR_STEPS } from "./lib/tour-steps";

// The positioning library is only needed once the tour opens, so the callout
// (its only @floating-ui consumer) is split out of the entry bundle. The
// spotlight needs no positioning library — just the already-measured rect.
const TourCallout = lazy(() =>
  import("./components/TourCallout").then((module) => ({ default: module.TourCallout })),
);

/**
 * First-run guided tour: anchored callouts over the home surface. Mounted by
 * HomePage once it has content; completion is stored per account, so the tour
 * is first-run per user, not per device.
 */
export function WelcomeTour() {
  const { active, stepIndex, stepCount, saveError, next, back, finish } = useWelcomeTour();
  const step = TOUR_STEPS[stepIndex];
  const element = useTourTarget(step.target, active);
  const rect = useAnchoredRect(element);
  const panelRef = useRef<HTMLDivElement>(null);

  // Focus trap, Escape-to-dismiss, and scroll lock for the overlay.
  useModalFocus(active, panelRef, finish);

  // Arrow keys drive the steps on top of the focus trap's Escape handling.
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

  return createPortal(
    <>
      <TourSpotlight rect={rect} />
      <Suspense fallback={null}>
        <TourCallout
          step={step}
          rect={rect}
          index={stepIndex}
          count={stepCount}
          panelRef={panelRef}
          saveError={saveError}
          onNext={next}
          onBack={back}
          onFinish={finish}
        />
      </Suspense>
    </>,
    document.body,
  );
}
