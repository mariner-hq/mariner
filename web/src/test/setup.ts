import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// jsdom doesn't implement scroll restoration; the router calls it on navigate.
Object.defineProperty(window, "scrollTo", {
  value: () => {},
  writable: true,
});

// jsdom has no media playback — the player's reset path calls load()
// defensively; stub it so the not-implemented warning doesn't spam every
// player test (play()/pause() are stubbed per-test where their behavior is
// under assertion).
Object.defineProperty(HTMLMediaElement.prototype, "load", {
  value: () => {},
  writable: true,
});

// jsdom (v25) doesn't implement PointerEvent. The seek bar's drag handling
// uses pointer events (the modern cross-browser standard); without this
// polyfill, fireEvent.pointer* falls back to a plain Event and loses its
// coordinates.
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

// jsdom also lacks pointer capture, which the seek bar uses so a drag keeps
// tracking outside the track. No-op stubs keep the handlers happy in tests.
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

// vitest globals are off, so RTL's auto-cleanup can't self-register — do it
// explicitly or rendered DOM leaks between tests in a file.
afterEach(() => {
  cleanup();
});
