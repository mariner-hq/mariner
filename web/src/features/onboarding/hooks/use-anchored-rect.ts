import { useLayoutEffect, useState } from "react";

/**
 * Track an element's viewport rect, updating on scroll, resize, and layout
 * changes so a fixed-position spotlight stays glued to it. Returns `null`
 * when there is no element (then the callout renders centered).
 */
export function useAnchoredRect(element: HTMLElement | null): DOMRect | null {
  const [rect, setRect] = useState<DOMRect | null>(null);

  useLayoutEffect(() => {
    if (!element) {
      setRect(null);
      return;
    }
    const measure = () => setRect(element.getBoundingClientRect());
    measure();
    window.addEventListener("resize", measure);
    window.addEventListener("scroll", measure, true);
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(measure) : null;
    observer?.observe(element);
    return () => {
      window.removeEventListener("resize", measure);
      window.removeEventListener("scroll", measure, true);
      observer?.disconnect();
    };
  }, [element]);

  return rect;
}
