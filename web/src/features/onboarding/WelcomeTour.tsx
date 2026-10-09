import { useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { useModalFocus } from "@/hooks/use-modal-focus";
import { TourCallout } from "./components/TourCallout";
import { TourSpotlight } from "./components/TourSpotlight";
import { useAnchoredRect } from "./hooks/use-anchored-rect";
import { useTourTarget } from "./hooks/use-tour-target";
import { useWelcomeTour } from "./hooks/use-welcome-tour";
import { TOUR_STEPS } from "./lib/tour-steps";

/**
 * First-run guided tour: anchored callouts over the home surface. Mounted by
 * HomePage once it has content; completion is stored per account, so the tour
 * is first-run per user, not per device.
 */
export function WelcomeTour({ enabled }: { enabled: boolean }) {
  const { active, stepIndex, stepCount, next, back, finish } = useWelcomeTour(enabled);
  const step = TOUR_STEPS[stepIndex];
  const element = useTourTarget(step.target, active);
  const rect = useAnchoredRect(element);
  const panelRef = useRef<HTMLDivElement>(null);

  // Focus trap, Escape-to-dismiss, and scroll lock for the overlay (ADR-049).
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
      <TourCallout
        step={step}
        reference={element}
        index={stepIndex}
        count={stepCount}
        panelRef={panelRef}
        onNext={next}
        onBack={back}
        onFinish={finish}
      />
    </>,
    document.body,
  );
}
