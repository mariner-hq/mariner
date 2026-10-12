import { describe, expect, it } from "vitest";
import { shellFor, SHELL_VARIANTS } from "@/features/personas/lib/shells";

describe("shellFor", () => {
  it("keeps the standard persona on the full rail", () => {
    const shell = shellFor("standard");
    expect(shell.layout).toBe("rail");
    expect(shell.capabilities.canSeeRatingText).toBe(true);
    expect(shell.capabilities.forcedReadingMode).toBe(false);
  });

  it("gives the grandparent a tile shell with forced reading mode", () => {
    const shell = shellFor("grandparent");
    expect(shell.layout).toBe("tiles");
    expect(shell.capabilities.forcedReadingMode).toBe(true);
    expect(shell.capabilities.largeTargets).toBe(true);
    expect(shell.nav.length).toBeGreaterThan(0);
  });

  it("hides rating text and simplifies nav for a kid", () => {
    const shell = shellFor("kid");
    expect(shell.layout).toBe("tiles");
    expect(shell.capabilities.canSeeRatingText).toBe(false);
    // Kid nav is a strict subset of the standard destinations.
    const standard = SHELL_VARIANTS.standard.nav.map((item) => item.to);
    expect(shell.nav.every((item) => standard.includes(item.to))).toBe(true);
  });
});
