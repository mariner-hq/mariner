import { describe, expect, it } from "vitest";
import { profileKindLabel } from "@/features/profile/lib/kind-label";
import { strings } from "@/lib/strings";

describe("profileKindLabel", () => {
  it("labels every known kind", () => {
    expect(profileKindLabel("standard")).toBe(strings.profile.kinds.standard);
    expect(profileKindLabel("kid")).toBe(strings.profile.kinds.kid);
    expect(profileKindLabel("grandparent")).toBe(strings.profile.kinds.grandparent);
  });

  it("falls back to the raw token for an unknown kind", () => {
    expect(profileKindLabel("wizard")).toBe("wizard");
  });

  it("defaults to standard when the kind is absent", () => {
    expect(profileKindLabel(null)).toBe(strings.profile.kinds.standard);
    expect(profileKindLabel(undefined)).toBe(strings.profile.kinds.standard);
  });
});
