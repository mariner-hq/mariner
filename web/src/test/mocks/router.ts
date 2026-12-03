import { vi } from "vitest";

/**
 * Helpers for mocking TanStack Router's `useNavigate`. Test files still make
 * the hoisted `vi.mock` call and spread the actual module.
 */

/** Create a vi.fn() for useNavigate. Call at module level (before vi.mock). */
export function createNavigateMock(): ReturnType<typeof vi.fn> {
  return vi.fn();
}
