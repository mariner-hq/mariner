import { vi } from "vitest";

/**
 * Helpers for mocking TanStack Router's useNavigate.
 *
 * Test files must still make the top-level vi.mock call (so Vitest hoists it):
 *
 *   const navigate = createNavigateMock();
 *   vi.mock("@tanstack/react-router", async (importOriginal) => {
 *     const actual = await importOriginal<typeof import("@tanstack/react-router")>();
 *     return { ...actual, useNavigate: () => navigate };
 *   });
 */

/** Create a vi.fn() for useNavigate. Call at module level (before vi.mock). */
export function createNavigateMock(): ReturnType<typeof vi.fn> {
  return vi.fn();
}
