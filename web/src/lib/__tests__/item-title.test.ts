import { describe, expect, it } from "vitest";
import { episodeContextLabel, itemDisplayTitle } from "@/lib/item-title";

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

describe("episodeContextLabel", () => {
  it("labels an up-next episode with its show and season/episode", () => {
    expect(
      episodeContextLabel({
        show_title: "Example Title",
        season_number: 2,
        episode_number: 5,
      }),
    ).toBe("Example Title · S2E5");
  });

  it("returns null unless the payload carries the whole context", () => {
    // Only the home feed's up-next rail sets these fields; a partially-set
    // payload must fall back to the card's own meta line, never a half label.
    expect(episodeContextLabel({})).toBeNull();
    expect(episodeContextLabel({ show_title: "Example Title" })).toBeNull();
    expect(
      episodeContextLabel({ show_title: "Example Title", season_number: 2 }),
    ).toBeNull();
    expect(episodeContextLabel({ show_title: "", season_number: 2, episode_number: 5 })).toBeNull();
  });
});
