import { useCallback, useId, useLayoutEffect, useMemo, type RefObject } from "react";
import { flip, offset, shift, useFloating, type Placement, type VirtualElement } from "@floating-ui/react";
import { ArrowLeft, ArrowRight, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { TourStep } from "../lib/tour-steps";

export interface TourCalloutProps {
  step: TourStep;
  /** The measured target rect, or `null` to center the callout. */
  rect: DOMRect | null;
  index: number;
  count: number;
  panelRef: RefObject<HTMLDivElement | null>;
  /** True when the completion write failed (shown inline). */
  saveError: boolean;
  onNext: () => void;
  onBack: () => void;
  onFinish: () => void;
}

/** Keep the callout on screen when the anchor sits low: the mobile bottom nav
 *  shares the `nav` target with the desktop rail, so a `right` placement there
 *  would be off-screen and left entirely to flip/shift. */
function effectivePlacement(placement: Placement, rect: DOMRect | null): Placement {
  if (rect && placement === "right" && rect.top > window.innerHeight / 2) return "top";
  return placement;
}

/**
 * The tour's step card: positioned next to the current target with Floating UI
 * (flip/shift keep it on screen), or centered when the target is hidden on
 * this viewport. The spotlight and this card share one measurement — the
 * virtual reference is built from the rect the tour already measured, so there
 * is no second listener pipeline. Keyboard handling and the focus trap live in
 * `WelcomeTour`.
 */
export function TourCallout({
  step,
  rect,
  index,
  count,
  panelRef,
  saveError,
  onNext,
  onBack,
  onFinish,
}: TourCalloutProps) {
  const reference = useMemo<VirtualElement | null>(
    () => (rect ? { getBoundingClientRect: () => rect } : null),
    [rect],
  );
  const { refs, floatingStyles } = useFloating({
    placement: effectivePlacement(step.placement, rect),
    strategy: "fixed",
    middleware: [offset(14), flip({ padding: 12 }), shift({ padding: 12 })],
  });
  // `elements.reference` only accepts a real Element, so a measured virtual
  // reference goes through the position-reference setter instead.
  useLayoutEffect(() => {
    refs.setPositionReference(reference);
  }, [refs, reference]);

  const anchored = reference !== null;
  const isLast = index === count - 1;
  const titleId = useId();

  const setRefs = useCallback(
    (node: HTMLDivElement | null) => {
      if (anchored) refs.setFloating(node);
      panelRef.current = node;
    },
    [anchored, refs, panelRef],
  );

  return (
    <div
      ref={setRefs}
      tabIndex={-1}
      role="dialog"
      aria-modal="true"
      aria-labelledby={titleId}
      style={anchored ? floatingStyles : undefined}
      className={cn(
        "z-tour-callout w-80 max-w-tour-callout rounded-xl border border-outline-variant bg-surface-container-high p-5 shadow-2xl focus:outline-none",
        !anchored && "fixed left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2",
      )}
    >
      <div className="flex items-start justify-between gap-3">
        <h2 id={titleId} className="text-headline-md font-headline-md text-on-surface">
          {step.title}
        </h2>
        <button
          type="button"
          onClick={onFinish}
          aria-label={strings.common.closeDialog}
          className="-mr-1 -mt-1 shrink-0 rounded-full p-1 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
        >
          <X className="h-4 w-4" aria-hidden="true" />
        </button>
      </div>

      <p className="mt-2 text-body-md text-on-surface-variant">{step.body}</p>

      {saveError && (
        <p role="alert" className="mt-2 text-xs text-error">
          {strings.tour.saveError}
        </p>
      )}

      <div className="mt-4 flex items-center gap-1.5" aria-hidden="true">
        {Array.from({ length: count }, (_, dotIndex) => (
          <span
            key={dotIndex}
            className={cn(
              "h-1.5 rounded-full transition-all",
              dotIndex === index ? "w-6 bg-accent-sea-glass" : "w-1.5 bg-surface-container-highest",
            )}
          />
        ))}
      </div>
      <p className="sr-only" role="status" aria-live="polite">
        {strings.tour.stepOf(index + 1, count)}
      </p>

      <div className="mt-5 flex items-center justify-between gap-2">
        <button
          type="button"
          onClick={onFinish}
          className="text-body-md text-on-surface-variant transition-colors hover:text-on-surface"
        >
          {strings.tour.skip}
        </button>
        <div className="flex items-center gap-2">
          {index > 0 && (
            <Button variant="ghost" size="sm" className="gap-1.5" onClick={onBack}>
              <ArrowLeft className="h-4 w-4" aria-hidden="true" />
              {strings.tour.back}
            </Button>
          )}
          <Button variant="accent" size="sm" className="gap-1.5" onClick={isLast ? onFinish : onNext}>
            {isLast ? strings.tour.done : strings.tour.next}
            <ArrowRight className="h-4 w-4" aria-hidden="true" />
          </Button>
        </div>
      </div>
    </div>
  );
}
