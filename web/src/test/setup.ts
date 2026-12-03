import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// jsdom doesn't implement scroll restoration; the router calls it on navigate.
Object.defineProperty(window, "scrollTo", {
  value: () => {},
  writable: true,
});

// jsdom has no media playback — stub load() so the player's reset path doesn't
// spam warnings; play()/pause() are stubbed per-test where asserted.
Object.defineProperty(HTMLMediaElement.prototype, "load", {
  value: () => {},
  writable: true,
});

// jsdom (v25) lacks PointerEvent; without this polyfill fireEvent.pointer*
// falls back to a plain Event and loses its coordinates.
if (typeof window.PointerEvent === "undefined") {
  class PointerEventPolyfill extends MouseEvent {
    pointerId: number;
    pointerType: string;
    isPrimary: boolean;
    constructor(type: string, init: PointerEventInit = {}) {
      super(type, init);
      this.pointerId = init.pointerId ?? 1;
      this.pointerType = init.pointerType ?? "mouse";
      this.isPrimary = init.isPrimary ?? true;
    }
  }
  Object.defineProperty(window, "PointerEvent", {
    value: PointerEventPolyfill,
    writable: true,
    configurable: true,
  });
}

// jsdom lacks pointer capture, which the seek bar's drag uses to keep tracking
// outside the track.
if (typeof Element.prototype.setPointerCapture === "undefined") {
  Object.defineProperty(Element.prototype, "setPointerCapture", {
    value: () => {},
    writable: true,
  });
  Object.defineProperty(Element.prototype, "releasePointerCapture", {
    value: () => {},
    writable: true,
  });
}

// vitest globals are off, so RTL's auto-cleanup can't self-register.
afterEach(() => {
  cleanup();
});
