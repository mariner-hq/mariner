import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// vitest globals are off, so RTL's auto-cleanup can't self-register — do it
// explicitly or rendered DOM leaks between tests in a file.
afterEach(() => {
  cleanup();
});
