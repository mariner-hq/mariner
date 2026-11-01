import { describe, expect, it } from "vitest";
import { parsePageParam, parseSearch, stringifySearch } from "@/lib/search-serialization";

describe("search serialization", () => {
  it("writes params verbatim so a shared URL is readable", () => {
    const query = stringifySearch({
      sort: "title_asc",
      view: "list",
      genre_in: "g1,g2",
      year_gte: "2010",
      watched_eq: "false",
    });

    // No JSON quoting: a year is `2010`, not `%222010%22`, and a boolean keeps
    // its own spelling.
    expect(query).toBe(
      "?sort=title_asc&view=list&genre_in=g1%2Cg2&year_gte=2010&watched_eq=false",
    );
    expect(query).not.toContain("%22");
    expect(query).not.toContain("%5C");
  });

  it("reads every param back as the string the URL carried", () => {
    expect(parseSearch("?year_gte=2010&watched_eq=false&q=123")).toEqual({
      year_gte: "2010",
      watched_eq: "false",
      q: "123",
    });
  });

  it("round-trips a browse search", () => {
    const state = { sort: "year_desc", view: "grid", genre_in: "g1,g2", year_gte: "2010" };
    expect(parseSearch(stringifySearch(state))).toEqual(state);
  });

  it("keeps a non-string value round-trippable", () => {
    // No route stores one today, but a boolean must not serialize to
    // "[object Object]" if one appears.
    expect(stringifySearch({ schedule: true })).toBe("?schedule=true");
    expect(parseSearch("?schedule=true")).toEqual({ schedule: "true" });
  });
});

describe("parsePageParam", () => {
  it("accepts only strict integers above page one", () => {
    expect(parsePageParam("2")).toBe(2);
    expect(parsePageParam("10")).toBe(10);
    expect(parsePageParam(3)).toBe(3);
    expect(parsePageParam("1")).toBeUndefined();
    expect(parsePageParam("0")).toBeUndefined();
    expect(parsePageParam("-2")).toBeUndefined();
    expect(parsePageParam("2abc")).toBeUndefined();
    expect(parsePageParam("2.5")).toBeUndefined();
    expect(parsePageParam(null)).toBeUndefined();
  });
});
