import { useCallback, useLayoutEffect, useState } from "react";
import { findVisibleTourTarget, type TourTarget } from "../lib/tour-targets";

/**
 * Resolve a tour target's live anchor element while the step is active.
 *
 * The target can mount a frame after the tour opens (lazy content, suspense),
 * so resolution is retried on the next frame and re-run on resize. Components
 * opt in with `data-tour="<id>"` instead of the tour reaching into their
 * internals; a target rendered more than once resolves to the visible copy.
 */
export function useTourTarget(target: TourTarget, active: boolean): HTMLElement | null {
  const [element, setElement] = useState<HTMLElement | null>(null);

  const resolve = useCallback(() => {
    setElement(findVisibleTourTarget(target));
  }, [target]);

  useLayoutEffect(() => {
    if (!active) {
      setElement(null);
      return;
    }
    resolve();
    const frame = window.requestAnimationFrame(resolve);
    window.addEventListener("resize", resolve);
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(resolve) : null;
    observer?.observe(document.body);
    return () => {
      window.cancelAnimationFrame(frame);
      window.removeEventListener("resize", resolve);
      observer?.disconnect();
    };
  }, [active, resolve]);

  return element;
}
