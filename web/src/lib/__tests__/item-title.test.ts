import { describe, expect, it } from "vitest";
import { itemDisplayTitle } from "@/lib/item-title";

describe("itemDisplayTitle", () => {
  it("returns the real title when present", () => {
    expect(itemDisplayTitle({ title: "Pilot", episode_number: 1 })).toBe("Pilot");
  });

  it("renders the localized Episode N fallback for unnamed episodes", () => {
    // The empty-title "unnamed" marker surfaces as `""` or `null` from the API.
    expect(itemDisplayTitle({ title: "", episode_number: 5 })).toBe("Episode 5");
    expect(itemDisplayTitle({ title: null, episode_number: 5 })).toBe("Episode 5");
  });

  it("returns null for a non-episode without a title", () => {
    expect(itemDisplayTitle({ title: null, episode_number: null })).toBeNull();
    expect(itemDisplayTitle({ title: null })).toBeNull();
  });
});
