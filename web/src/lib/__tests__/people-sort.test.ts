import { describe, expect, it } from "vitest";
import { peopleSortParams, PEOPLE_DEFAULT_SORT } from "@/lib/people-sort";

describe("peopleSortParams", () => {
  it("splits a serialized token into the endpoint's sort + direction", () => {
    expect(peopleSortParams("credits_desc")).toEqual({ sort: "credits", direction: "desc" });
    expect(peopleSortParams("name_asc")).toEqual({ sort: "name", direction: "asc" });
    expect(peopleSortParams("recent_desc")).toEqual({ sort: "recent", direction: "desc" });
  });

  it("uses the primary key when multiple are serialized", () => {
    expect(peopleSortParams("name_asc,credits_desc")).toEqual({ sort: "name", direction: "asc" });
  });

  it("falls back to credits for malformed or unknown tokens", () => {
    expect(peopleSortParams("")).toEqual({ sort: "credits" });
    expect(peopleSortParams("nonsense_desc")).toEqual({ sort: "credits" });
    expect(peopleSortParams("name_sideways")).toEqual({ sort: "name" });
  });

  it("defaults to credits descending", () => {
    expect(peopleSortParams(PEOPLE_DEFAULT_SORT)).toEqual({ sort: "credits", direction: "desc" });
  });
});
