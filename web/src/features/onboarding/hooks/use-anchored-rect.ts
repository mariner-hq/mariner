import { useLayoutEffect, useState } from "react";

/**
 * Track an element's viewport rect, updating on scroll, resize, and layout
 * changes so a fixed-position spotlight stays glued to it. Returns `null`
 * when there is no element (then the callout renders centered).
 *
 * The first measurement is synchronous so the initial paint is anchored;
 * subsequent scroll/resize/layout updates are coalesced to at most one
 * measure per animation frame (an unthrottled capture-scroll listener would
 * force a synchronous layout on every event).
 */
export function useAnchoredRect(element: HTMLElement | null): DOMRect | null {
  const [rect, setRect] = useState<DOMRect | null>(null);

  useLayoutEffect(() => {
    if (!element) {
      setRect(null);
      return;
    }
    let frame = 0;
    const schedule = () => {
      if (frame) return;
      frame = window.requestAnimationFrame(() => {
        frame = 0;
        setRect(element.getBoundingClientRect());
      });
    };
    setRect(element.getBoundingClientRect());
    window.addEventListener("resize", schedule);
    window.addEventListener("scroll", schedule, true);
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(schedule) : null;
    observer?.observe(element);
    return () => {
      if (frame) window.cancelAnimationFrame(frame);
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
      observer?.disconnect();
    };
  }, [element]);

  return rect;
}
