import { describe, expect, it } from "vitest";
import {
  POSTER_ASPECTS,
  itemPosterAspect,
  isMediaFilter,
  isRequestFilter,
  isRequestTab,
  isViewMode,
} from "@/lib/constants";

describe("itemPosterAspect", () => {
  it("maps TV items (season_id) to the video aspect", () => {
    expect(itemPosterAspect({ season_id: "s1" })).toBe(POSTER_ASPECTS.tv);
  });

  it("maps music items (album_id) to the square aspect", () => {
    expect(itemPosterAspect({ album_id: "a1" })).toBe(POSTER_ASPECTS.music);
  });

  it("defaults plain items to the movie (2:3) aspect", () => {
    expect(itemPosterAspect({})).toBe(POSTER_ASPECTS.movie);
    expect(itemPosterAspect({ season_id: null, album_id: null })).toBe(POSTER_ASPECTS.movie);
  });

  it("prefers the TV marker when both are set (an episode can live on an album page)", () => {
    expect(itemPosterAspect({ season_id: "s1", album_id: "a1" })).toBe(POSTER_ASPECTS.tv);
  });
});

describe("isMediaFilter", () => {
  it("accepts the vocabulary", () => {
    expect(isMediaFilter("all")).toBe(true);
    expect(isMediaFilter("movie")).toBe(true);
    expect(isMediaFilter("tv")).toBe(true);
    expect(isMediaFilter("music")).toBe(true);
    expect(isMediaFilter("people")).toBe(true);
  });

  it("rejects unknown values", () => {
    expect(isMediaFilter("series")).toBe(false);
    expect(isMediaFilter(undefined)).toBe(false);
    expect(isMediaFilter(42)).toBe(false);
  });
});

describe("isRequestFilter", () => {
  it("accepts the vocabulary", () => {
    expect(isRequestFilter("all")).toBe(true);
    expect(isRequestFilter("pending")).toBe(true);
    expect(isRequestFilter("added")).toBe(true);
    expect(isRequestFilter("declined")).toBe(true);
    expect(isRequestFilter("exists")).toBe(true);
  });

  it("rejects unknown values", () => {
    expect(isRequestFilter("review")).toBe(false);
    expect(isRequestFilter(null)).toBe(false);
  });
});

describe("isRequestTab", () => {
  it("accepts the two request tabs", () => {
    expect(isRequestTab("mine")).toBe(true);
    expect(isRequestTab("explore")).toBe(true);
    expect(isRequestTab("admin")).toBe(false);
    expect(isRequestTab(null)).toBe(false);
  });
});

describe("isViewMode", () => {
  it("accepts the vocabulary and rejects unknown URL values", () => {
    expect(isViewMode("grid")).toBe(true);
    expect(isViewMode("list")).toBe(true);
    expect(isViewMode("table")).toBe(false);
    expect(isViewMode(undefined)).toBe(false);
  });
});

