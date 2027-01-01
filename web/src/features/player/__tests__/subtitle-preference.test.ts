import { describe, expect, it } from "vitest";
import { selectSubtitleTrack } from "@/features/player/lib/subtitle-preference";
import type { components } from "@/types/api";

type SubtitleResponse = components["schemas"]["SubtitleResponse"];

function track(overrides: Partial<SubtitleResponse> = {}): SubtitleResponse {
  return {
    id: "sub-1",
    media_item_id: "item-1",
    language: "en",
    format: "vtt",
    source: "embedded",
    forced: false,
    is_default: false,
    servable: true,
    burnable: false,
    hearing_impaired: false,
    created_at: 0,
    updated_at: 0,
    ...overrides,
  };
}

describe("selectSubtitleTrack", () => {
  it("returns nothing when mode is off or there are no tracks", () => {
    expect(selectSubtitleTrack([track()], "off", "en", false, "ja")).toBeNull();
    expect(selectSubtitleTrack([], "always", "en", false, null)).toBeNull();
  });

  it("matches equivalent tags for both subtitle and foreign audio selection", () => {
    const french = track({ id: "fr", language: "fre" });
    expect(selectSubtitleTrack([track(), french], "always", "fr-CA", false, "eng")?.id).toBe("fr");
    expect(selectSubtitleTrack([french], "foreign_audio", "fr", false, "fra")).toBeNull();
  });

  it("picks the preferred-language track", () => {
    const en = track({ id: "en" });
    const fr = track({ id: "fr", language: "fr", is_default: true });
    expect(selectSubtitleTrack([en, fr], "always", "en", false, null)?.id).toBe("en");
  });

  it("falls back to the container default when the language misses", () => {
    const defaultTrack = track({ id: "default", language: "fr", is_default: true });
    expect(selectSubtitleTrack([defaultTrack], "always", "de", false, null)?.id).toBe("default");
  });

  it("falls back to the container default for an empty preference", () => {
    const defaultTrack = track({ id: "default", is_default: true });
    expect(selectSubtitleTrack([defaultTrack], "always", "", false, null)?.id).toBe("default");
    expect(selectSubtitleTrack([track({ is_default: false })], "always", "", false, null)).toBeNull();
  });

  it("prefers forced tracks within a language match", () => {
    const plain = track({ id: "plain" });
    const forced = track({ id: "forced", forced: true });
    expect(selectSubtitleTrack([plain, forced], "always", "en", true, null)?.id).toBe("forced");
  });

  it("prefers any forced track when the language misses", () => {
    const forced = track({ id: "forced", language: "fr", forced: true });
    const fallback = track({ id: "default", language: "fr", is_default: true });
    expect(selectSubtitleTrack([fallback, forced], "always", "de", true, null)?.id).toBe("forced");
  });

  it("only adds subtitles for foreign audio in foreign_audio mode", () => {
    const en = track({ id: "en" });
    const defaultTrack = track({ id: "default", is_default: true });
    expect(selectSubtitleTrack([en, defaultTrack], "foreign_audio", "en", false, "en")?.id).toBe(
      "default",
    );
    expect(selectSubtitleTrack([en, defaultTrack], "foreign_audio", "en", false, "ja")?.id).toBe("en");
    expect(selectSubtitleTrack([defaultTrack], "foreign_audio", "", false, "ja")?.id).toBe("default");
  });

  it("ignores non-servable formats", () => {
    const pgs = track({ id: "pgs", format: "hdmv_pgs_subtitle", is_default: true, servable: false });
    const vttDefault = track({ id: "vtt", format: "vtt", is_default: true });
    expect(selectSubtitleTrack([pgs], "always", "", false, null)).toBeNull();
    expect(selectSubtitleTrack([pgs, vttDefault], "always", "", false, null)?.id).toBe("vtt");
  });
});
