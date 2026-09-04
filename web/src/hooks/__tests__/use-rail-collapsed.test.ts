import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useRailCollapsed } from "@/hooks/use-rail-collapsed";
import { FakeLocalStorage } from "@/test/mocks";

describe("useRailCollapsed", () => {
  beforeEach(() => {
    FakeLocalStorage.reset();
    vi.stubGlobal("localStorage", FakeLocalStorage);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("defaults to the expanded rail when nothing is persisted", () => {
    const { result } = renderHook(() => useRailCollapsed());
    expect(result.current[0]).toBe(false);
  });

  it("toggles the rail and persists the choice", () => {
    const { result } = renderHook(() => useRailCollapsed());

    act(() => result.current[1]());
    expect(result.current[0]).toBe(true);
    expect(FakeLocalStorage.getItem("mariner.shell.rail")).toBe("collapsed");

    act(() => result.current[1]());
    expect(result.current[0]).toBe(false);
    expect(FakeLocalStorage.getItem("mariner.shell.rail")).toBe("expanded");
  });

  it("restores a persisted collapsed preference", () => {
    FakeLocalStorage.setItem("mariner.shell.rail", "collapsed");
    const { result } = renderHook(() => useRailCollapsed());
    expect(result.current[0]).toBe(true);
  });

  it("falls back to expanded for unknown or malformed values (ADR-057)", () => {
    FakeLocalStorage.setItem("mariner.shell.rail", "banana");
    const { result } = renderHook(() => useRailCollapsed());
    expect(result.current[0]).toBe(false);
  });

  it("keeps the expanded default when storage is unavailable", () => {
    // A throwing localStorage (private mode / disabled cookies) must not break
    // the toggle — read falls back to expanded, writes are swallowed.
    const brokenStorage = {
      getItem: () => {
        throw new Error("denied");
      },
      setItem: () => {
        throw new Error("denied");
      },
    };
    vi.stubGlobal("localStorage", brokenStorage);

    const { result } = renderHook(() => useRailCollapsed());
    expect(result.current[0]).toBe(false);
    expect(() => act(() => result.current[1]())).not.toThrow();
    expect(result.current[0]).toBe(true);
  });
});
