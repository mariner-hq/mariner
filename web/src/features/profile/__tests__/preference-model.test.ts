import { describe, expect, it } from "vitest";
import {
  controlForKind,
  oneOfOptions,
  preferenceLabel,
  sectionLabel,
} from "@/features/profile/lib/preference-model";

describe("preference model", () => {
  it("maps each kind to its control", () => {
    expect(controlForKind("bool")).toBe("switch");
    expect(controlForKind("percent")).toBe("slider");
    expect(controlForKind("language")).toBe("language");
    expect(controlForKind("oneof")).toBe("select");
  });

  it("provides options for the shipped oneof preferences", () => {
    expect(oneOfOptions("playback.resume_behaviour").map((o) => o.value)).toEqual([
      "ask",
      "resume",
      "restart",
    ]);
    expect(oneOfOptions("subtitles.default_mode").length).toBe(3);
    expect(oneOfOptions("unknown.key")).toEqual([]);
  });

  it("falls back to the raw key for an unlabelled preference", () => {
    expect(preferenceLabel("playback.default_volume")).toBe("Default volume");
    expect(preferenceLabel("playback.future_key")).toBe("playback.future_key");
    expect(sectionLabel("accessibility")).toBe("Accessibility");
    expect(sectionLabel("experimental")).toBe("experimental");
  });
});
