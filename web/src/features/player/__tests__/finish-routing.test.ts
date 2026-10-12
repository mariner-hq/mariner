import { describe, expect, it } from "vitest";
import { finishAction } from "@/features/player/lib/finish-routing";

describe("finishAction", () => {
  it("stays put for the stay behaviour", () => {
    expect(finishAction("stay", { party: false, hasItem: true })).toBe("stay");
  });

  it("goes home when asked", () => {
    expect(finishAction("home", { party: false, hasItem: true })).toBe("home");
  });

  it("goes to the item page when asked and an item is known", () => {
    expect(finishAction("details", { party: false, hasItem: true })).toBe("details");
  });

  it("stays put for details without an item", () => {
    expect(finishAction("details", { party: false, hasItem: false })).toBe("stay");
  });

  it("never navigates in party mode", () => {
    expect(finishAction("home", { party: true, hasItem: true })).toBe("stay");
    expect(finishAction("details", { party: true, hasItem: true })).toBe("stay");
  });
});
