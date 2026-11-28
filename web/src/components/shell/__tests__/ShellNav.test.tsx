import { describe, expect, it } from "vitest";
import { BOTTOM_NAV, KID_NAV, PRIMARY_NAV, SIMPLE_NAV, navFor } from "@/components/shell/ShellNav";

const destinations = (items: readonly { to: string }[]) => items.map((item) => item.to);

describe("navFor", () => {
  it("returns the full destination set by default", () => {
    expect(navFor(undefined)).toBe(PRIMARY_NAV);
    expect(navFor(null)).toBe(PRIMARY_NAV);
    expect(navFor("full")).toBe(PRIMARY_NAV);
  });

  it("returns the simple set for the grandparent persona", () => {
    expect(navFor("simple")).toBe(SIMPLE_NAV);
    expect(destinations(SIMPLE_NAV)).toEqual(["/", "/library", "/favorites", "/downloads"]);
  });

  it("returns the kid set for the kid persona", () => {
    expect(navFor("kid")).toBe(KID_NAV);
    expect(destinations(KID_NAV)).toEqual(["/", "/library", "/favorites"]);
  });

  it("keeps the mobile bottom bar a subset of the rail", () => {
    const rail = destinations(PRIMARY_NAV);
    for (const to of destinations(BOTTOM_NAV)) {
      expect(rail).toContain(to);
    }
    expect(destinations(BOTTOM_NAV)).toEqual(["/", "/library", "/favorites"]);
  });
});
