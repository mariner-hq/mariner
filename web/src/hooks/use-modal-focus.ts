import { useEffect, useRef, type RefObject } from "react";
import { focusablesIn } from "@/lib/focus";

/**
 * Modal focus management shared by the Dialog primitive and the player side
 * panels: moves focus into the panel on open, traps Tab (with wrap-around),
 * closes on Escape, restores focus to the previously-focused element on
 * close, and locks body scroll while open.
 *
 * `onClose` is kept in a ref so callers can pass inline callbacks without
 * re-running the effect. `panelRef` must be attached to a focusable element
 * (tabIndex={-1} is the usual pattern).
 */
export function useModalFocus(open: boolean, panelRef: RefObject<HTMLElement | null>, onClose: () => void) {
  const onCloseRef = useRef(onClose);
  useEffect(() => {
    onCloseRef.current = onClose;
  });

  useEffect(() => {
    if (!open) return;
    const previouslyFocused = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const panel = panelRef.current;

    // Move focus into the panel (the panel itself — it's focusable via tabIndex).
    panel?.focus();

    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        onCloseRef.current();
        return;
      }
      if (event.key !== "Tab" || !panel) return;
      const focusables = focusablesIn(panel);
      if (focusables.length === 0) return;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const active = document.activeElement;
      // Tab from the panel itself or the last control wraps to the first;
      // Shift+Tab from the panel itself or the first control wraps to the last.
      if (event.shiftKey && (active === first || active === panel)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && (active === last || active === panel)) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    document.body.style.overflow = "hidden";
    return () => {
      document.removeEventListener("keydown", onKey);
      document.body.style.overflow = "";
      previouslyFocused?.focus();
    };
  }, [open, panelRef]);
}
