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

/** Global player keyboard shortcuts. The listener is skipped while an
 *  interactive control has focus (native space/arrow behavior wins) and is
 *  gated by `active`, since it is mounted at auth-guard level, not per player. */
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
      if (target instanceof Element && target.closest("input, textarea, select, button, a, [role='slider'], [role='dialog']")) {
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
