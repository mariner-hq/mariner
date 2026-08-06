import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// jsdom doesn't implement scroll restoration; the router calls it on navigate.
Object.defineProperty(window, "scrollTo", {
  value: () => {},
  writable: true,
});

// vitest globals are off, so RTL's auto-cleanup can't self-register — do it
// explicitly or rendered DOM leaks between tests in a file.
afterEach(() => {
  cleanup();
});
