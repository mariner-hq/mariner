import { describe, expect, it } from "vitest";
import {
  controlForKind,
  oneOfOptions,
  preferenceLabel,
  preferenceSuffix,
  sectionLabel,
} from "@/features/profile/lib/preference-model";

describe("preference model", () => {
  it("maps each kind to its control", () => {
    expect(controlForKind("bool")).toBe("switch");
    expect(controlForKind("percent")).toBe("slider");
    expect(controlForKind("int")).toBe("range");
    expect(controlForKind("language")).toBe("language");
    expect(controlForKind("oneof")).toBe("select");
  });

  it("suffixes integer values from copy, falling back to none", () => {
    expect(preferenceSuffix("playback.next_up_wait")).toBe("s");
    expect(preferenceSuffix("playback.default_volume")).toBe("");
    expect(preferenceSuffix("playback.future_key")).toBe("");
  });

  it("builds oneof options from the server tokens (raw fallback)", () => {
    expect(oneOfOptions(["ask", "resume", "restart"]).map((o) => o.value)).toEqual([
      "ask",
      "resume",
      "restart",
    ]);
    expect(oneOfOptions(["off", "always", "foreign_audio"]).length).toBe(3);
    expect(oneOfOptions([])).toEqual([]);
    expect(oneOfOptions(["ask"])[0].label).toBe("Ask every time");
    // An unknown token still renders, with the raw value as its label.
    expect(oneOfOptions(["mystery"])[0]).toEqual({ value: "mystery", label: "mystery" });
  });

  it("falls back to the raw key for an unlabelled preference", () => {
    expect(preferenceLabel("playback.default_volume")).toBe("Default volume");
    expect(preferenceLabel("playback.future_key")).toBe("playback.future_key");
    expect(sectionLabel("accessibility")).toBe("Accessibility");
    expect(sectionLabel("experimental")).toBe("experimental");
  });
});
