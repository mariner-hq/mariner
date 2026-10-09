import type { RefObject } from "react";
import { autoUpdate, flip, offset, shift, useFloating } from "@floating-ui/react";
import { ArrowLeft, ArrowRight, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { TourStep } from "../lib/tour-steps";

export interface TourCalloutProps {
  step: TourStep;
  /** The live anchor element, or `null` to center the callout. */
  reference: HTMLElement | null;
  index: number;
  count: number;
  panelRef: RefObject<HTMLDivElement | null>;
  onNext: () => void;
  onBack: () => void;
  onFinish: () => void;
}

/**
 * The tour's step card: positioned next to the current target with Floating UI
 * (flip/shift keep it on screen), or centered when the target is hidden on
 * this viewport. Keyboard handling and the focus trap live in `WelcomeTour`.
 */
export function TourCallout({
  step,
  reference,
  index,
  count,
  panelRef,
  onNext,
  onBack,
  onFinish,
}: TourCalloutProps) {
  const { refs, floatingStyles } = useFloating({
    placement: step.placement,
    strategy: "fixed",
    middleware: [offset(14), flip({ padding: 12 }), shift({ padding: 12 })],
    whileElementsMounted: autoUpdate,
    elements: { reference },
  });

  const anchored = reference !== null;
  const isLast = index === count - 1;

  return (
    <div
      ref={(node) => {
        if (anchored) refs.setFloating(node);
        panelRef.current = node;
      }}
      tabIndex={-1}
      role="dialog"
      aria-modal="true"
      aria-label={strings.tour.title}
      style={anchored ? floatingStyles : undefined}
      className={cn(
        "z-[61] w-80 max-w-[calc(100vw-2rem)] rounded-xl border border-outline-variant bg-surface-container-high p-5 shadow-2xl focus:outline-none",
        !anchored && "fixed left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2",
      )}
    >
      <div className="flex items-start justify-between gap-3">
        <h2 className="text-headline-md font-headline-md text-on-surface">{step.title}</h2>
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
      <p className="sr-only">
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
