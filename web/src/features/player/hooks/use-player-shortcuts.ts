import { useEffect, useRef } from "react";

export interface PlayerShortcutHandlers {
  togglePlay: () => void;
  /** Seek relative to the current position, in seconds (negative = back). */
  seekBy: (delta: number) => void;
  /** Adjust volume by a signed amount on the 0–100 scale. */
  changeVolume: (delta: number) => void;
  toggleMute: () => void;
  toggleFullscreen: () => void;
  togglePip: () => void;
  /** Escape fallback — e.g. leave fullscreen. Modals close via their own trap. */
  closeOverlays: () => void;
  /** Skip the active intro/credits marker (no-op when no pill is shown). */
  skip: () => void;
}

/**
 * Global player keyboard shortcuts (design 07 P7.1 — they exist, they are
 * never rendered as UI clutter). Ignored while an interactive control has
 * focus so native behavior (space on a button, arrows on the seek bar or the
 * volume slider) wins instead of double-firing.
 *
 * `active` gates the whole listener: while nothing is playing, the window
 * handler must not swallow Space/arrows — keyboard scrolling and page-down
 * keep their native behavior on every page (the provider is mounted at the
 * auth-guard level, so without this gate it would hijack the app's keyboard
 * even when no player is open — ADR-049).
 */
export function usePlayerShortcuts(handlers: PlayerShortcutHandlers, active: boolean) {
  const handlersRef = useRef(handlers);
  useEffect(() => {
    handlersRef.current = handlers;
  });

  const activeRef = useRef(active);
  useEffect(() => {
    activeRef.current = active;
  }, [active]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!activeRef.current) return;
      const target = event.target;
      if (target instanceof HTMLElement && target.closest("input, textarea, select, button, a, [role='slider']")) {
        return;
      }
      const h = handlersRef.current;
      switch (event.key) {
        case " ":
        case "k":
          event.preventDefault();
          h.togglePlay();
          break;
        case "ArrowLeft":
          event.preventDefault();
          h.seekBy(-10);
          break;
        case "ArrowRight":
          event.preventDefault();
          h.seekBy(10);
          break;
        case "ArrowUp":
          event.preventDefault();
          h.changeVolume(5);
          break;
        case "ArrowDown":
          event.preventDefault();
          h.changeVolume(-5);
          break;
        case "m":
          h.toggleMute();
          break;
        case "f":
          h.toggleFullscreen();
          break;
        case "p":
          h.togglePip();
          break;
        case "s":
          h.skip();
          break;
        case "Escape":
          h.closeOverlays();
          break;
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);
}
