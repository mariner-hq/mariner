import { afterEach, describe, expect, it, vi } from "vitest";

import { clientSessionId } from "@/features/player/lib/client-session";

const KEY = "mariner.player.client-id";

afterEach(() => {
  vi.restoreAllMocks();
  window.sessionStorage.clear();
});

describe("clientSessionId", () => {
  it("persists the id in sessionStorage so a refresh keeps it", () => {
    const first = clientSessionId();
    expect(first).toBeTruthy();
    expect(window.sessionStorage.getItem(KEY)).toBe(first);
    expect(clientSessionId()).toBe(first);
  });

  it("falls back to a fresh random id when storage is unavailable", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("storage denied");
    });
    expect(clientSessionId()).toBeTruthy();
  });

  it("falls back when the write fails after a fresh id was generated", () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("quota exceeded");
    });
    expect(clientSessionId()).toBeTruthy();
  });
});
