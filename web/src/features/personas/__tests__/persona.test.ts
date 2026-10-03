import { describe, expect, it } from "vitest";
import { asPersonaKind } from "@/features/personas/lib/persona";

describe("asPersonaKind", () => {
  it("passes through the known personas", () => {
    expect(asPersonaKind("standard")).toBe("standard");
    expect(asPersonaKind("kid")).toBe("kid");
    expect(asPersonaKind("grandparent")).toBe("grandparent");
  });

  it("defaults unknown or missing kinds to standard", () => {
    expect(asPersonaKind("wizard")).toBe("standard");
    expect(asPersonaKind(undefined)).toBe("standard");
    expect(asPersonaKind(null)).toBe("standard");
  });
});
