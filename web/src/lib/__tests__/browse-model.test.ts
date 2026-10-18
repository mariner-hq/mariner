import { describe, expect, it } from "vitest";
import {
  clauseLabel,
  filterClauses,
  filterParams,
  paramKey,
  parseSortList,
  parseSortToken,
  setListParam,
  setNumberParam,
  setProviderScoreParam,
  setTextParam,
  serializeSortList,
  sortToken,
  toFilterNode,
  withoutParam,
  type FilterParams,
} from "@/lib/browse-model";

describe("sort tokens", () => {
  it("round-trips a multi-key sort list", () => {
    const keys = parseSortList("rating_desc,title_asc");
    expect(keys).toEqual([
      { field: "rating", direction: "desc" },
      { field: "title", direction: "asc" },
    ]);
    expect(serializeSortList(keys)).toBe("rating_desc,title_asc");
  });

  it("rejects unknown fields, directions, and malformed tokens", () => {
    expect(parseSortToken("nonsense_desc")).toBeNull();
    expect(parseSortToken("rating_sideways")).toBeNull();
    expect(parseSortToken("rating")).toBeNull();
    expect(parseSortToken("")).toBeNull();
  });

  it("builds a token from a key", () => {
    expect(sortToken({ field: "year", direction: "desc" })).toBe("year_desc");
  });
});

describe("filter params", () => {
  it("names a param after its field and operator", () => {
    expect(paramKey("year", "gte")).toBe("year_gte");
    expect(paramKey("content_rating", "in")).toBe("content_rating_in");
  });

  it("keeps only the params that encode a valid clause", () => {
    const params = filterParams({
      year_gte: "2010",
      genre_in: "g1,g2",
      // Not clause params — page state.
      sort: "title_asc",
      view: "grid",
      library: "lib-1",
      // Malformed clauses are dropped, never trusted.
      year_sideways: "2010",
      nope_gte: "1",
      year_gte_extra: "1",
      rating_gte: "not a number",
      year_gte_bad: undefined,
    });

    expect(params).toEqual({ year_gte: "2010", genre_in: "g1,g2" });
  });

  it("decodes each field's payload into the API value type", () => {
    const clauses = filterClauses({
      genre_in: "g1,g2",
      year_gte: "2010",
      rating_lte: "7.5",
      watched_eq: "false",
      company_contains: "A24",
      title_contains: "Dune",
    });

    expect(clauses.map(({ field, operator, value }) => ({ field, operator, value }))).toEqual([
      { field: "genre", operator: "in", value: { type: "text_list", value: ["g1", "g2"] } },
      { field: "year", operator: "gte", value: { type: "number", value: 2010 } },
      { field: "rating", operator: "lte", value: { type: "float", value: 7.5 } },
      { field: "watched", operator: "eq", value: { type: "bool", value: false } },
      { field: "company", operator: "contains", value: { type: "text", value: "A24" } },
      { field: "title", operator: "contains", value: { type: "text", value: "Dune" } },
    ]);
  });

  it("drops a field/operator pair the API would reject", () => {
    // `year_eq`, `title_eq`, `genre_eq`, `kind_contains`, `watched_in` are all
    // outside the compiler's matrix: never send what a 422 awaits.
    expect(filterParams({ year_eq: "2000" })).toEqual({});
    expect(filterParams({ title_eq: "Dune" })).toEqual({});
    expect(filterParams({ genre_eq: "g1" })).toEqual({});
    expect(filterParams({ kind_contains: "movie" })).toEqual({});
    expect(filterParams({ watched_in: "true" })).toEqual({});
    // …and the pairs the matrix does allow survive.
    expect(filterParams({ year_gte: "2000", genre_not_in: "g1", title_contains: "Dune" })).toEqual({
      year_gte: "2000",
      genre_not_in: "g1",
      title_contains: "Dune",
    });
  });

  it("round-trips a `not_in` / `not_eq` param through the encoder", () => {
    const without = setListParam({}, "genre", ["g1", "g2"], "not_in");
    expect(without).toEqual({ genre_not_in: "g1,g2" });
    expect(filterClauses(without)[0].operator).toBe("not_in");

    const neq = setTextParam({}, "original_language", "not_eq", "en");
    expect(filterClauses(neq)[0].operator).toBe("not_eq");
  });

  it("refuses a fractional value on a whole-number field", () => {
    // The input and the parser must agree, or the value silently disappears.
    expect(setNumberParam({}, "year", "gte", "2000.5")).toEqual({});
    expect(setNumberParam({}, "year", "gte", "2000")).toEqual({ year_gte: "2000" });
    expect(setNumberParam({}, "rating", "gte", "7.5")).toEqual({ rating_gte: "7.5" });
  });

  it("rejects payloads a field cannot hold", () => {
    // A whole-number field refuses a fraction; a boolean refuses free text.
    expect(filterClauses({ year_gte: "2010.5" })).toEqual([]);
    expect(filterClauses({ watched_eq: "maybe" })).toEqual([]);
    expect(filterClauses({ genre_in: " , " })).toEqual([]);
    expect(filterClauses({ company_contains: "   " })).toEqual([]);
  });

  it("gives every clause a distinct id and keeps URL order", () => {
    const clauses = filterClauses({ year_gte: "2010", genre_in: "g1" });
    expect(clauses.map((clause) => clause.id)).toEqual(["param-year_gte", "param-genre_in"]);
  });

  it("compiles to one AND group, and to undefined when empty", () => {
    expect(toFilterNode({})).toBeUndefined();
    expect(toFilterNode({ genre_in: "g1", year_gte: "1990" })).toEqual({
      kind: "group",
      conjunction: "and",
      children: [
        {
          kind: "clause",
          field: "genre",
          operator: "in",
          value: { type: "text_list", value: ["g1"] },
        },
        {
          kind: "clause",
          field: "year",
          operator: "gte",
          value: { type: "number", value: 1990 },
        },
      ],
    });
  });
});

describe("param setters", () => {
  const empty: FilterParams = {};

  it("adds, replaces, and clears a clause param", () => {
    const withYear = setNumberParam(empty, "year", "gte", "2010");
    expect(withYear).toEqual({ year_gte: "2010" });

    // A malformed or blank value clears the param rather than storing junk.
    expect(setNumberParam(withYear, "year", "gte", "")).toEqual({});
    expect(setNumberParam(withYear, "year", "gte", "abc")).toEqual({});
    expect(setTextParam(empty, "company", "contains", "  ")).toEqual({});
    expect(setListParam(empty, "genre", [])).toEqual({});
  });

  it("keeps a year range as two independent params", () => {
    const range = setNumberParam(setNumberParam(empty, "year", "gte", "1990"), "year", "lte", "1999");
    expect(range).toEqual({ year_gte: "1990", year_lte: "1999" });
    // Clearing one bound leaves the other.
    expect(withoutParam(range, "year_gte")).toEqual({ year_lte: "1999" });
  });

  it("joins list values and trims text", () => {
    expect(setListParam(empty, "genre", ["g1", "g2"])).toEqual({ genre_in: "g1,g2" });
    expect(setTextParam(empty, "company", "contains", "  A24  ")).toEqual({ company_contains: "A24" });
  });

  it("clamps the Mariner score to the 0–100 axis the API validates", () => {
    expect(setNumberParam(empty, "mariner_score", "gte", "150")).toEqual({ mariner_score_gte: "100" });
    expect(setNumberParam(empty, "mariner_score", "lte", "-5")).toEqual({ mariner_score_lte: "0" });
  });
});

describe("chip labels", () => {
  it("derives text from the clause, resolving genre ids through the lookup", () => {
    const [genre] = filterClauses({ genre_in: "g1" });
    expect(clauseLabel(genre, { genreName: (id) => (id === "g1" ? "Adventure" : undefined) })).toBe(
      "Genre: Adventure",
    );
    // Without a lookup the stored token is the honest fallback.
    expect(clauseLabel(genre)).toBe("Genre: g1");
  });

  it("resolves library and person ids to names", () => {
    const [library] = filterClauses({ library_in: "lib-1" });
    const [person] = filterClauses({ person_in: "p-1" });
    expect(
      clauseLabel(library, { libraryName: (id) => (id === "lib-1" ? "Movies" : undefined) }),
    ).toBe("Library: Movies");
    expect(
      clauseLabel(person, { personName: (id) => (id === "p-1" ? "Keanu Reeves" : undefined) }),
    ).toBe("Person: Keanu Reeves");
  });

  it("labels the range and text fields the sheet can build", () => {
    const [year] = filterClauses({ year_gte: "2000" });
    const [rating] = filterClauses({ rating_lte: "8" });
    const [kind] = filterClauses({ kind_in: "movie,tv" });
    const [rated] = filterClauses({ content_rating_in: "PG-13" });
    const [company] = filterClauses({ company_contains: "A24" });
    const [network] = filterClauses({ network_contains: "HBO" });
    const [language] = filterClauses({ original_language_eq: "en" });
    const [country] = filterClauses({ country_eq: "US" });
    const [title] = filterClauses({ title_contains: "Dune" });

    expect(clauseLabel(year)).toBe("Year ≥ 2000");
    expect(clauseLabel(rating)).toBe("Rating ≤ 8");
    expect(clauseLabel(kind)).toBe("Type: Movies, TV");
    expect(clauseLabel(rated)).toBe("Rated: PG-13");
    expect(clauseLabel(company)).toBe("Studio: A24");
    expect(clauseLabel(network)).toBe("Network: HBO");
    expect(clauseLabel(language)).toBe("Language: en");
    expect(clauseLabel(country)).toBe("Country: US");
    expect(clauseLabel(title)).toBe("Title contains “Dune”");
  });

  it("falls back to a field/value summary for vocabulary the sheet does not build", () => {
    const [runtime] = filterClauses({ runtime_gte: "90" });
    expect(clauseLabel(runtime)).toBe("runtime: 90");
  });
});

describe("per-provider score clauses", () => {
  it("round-trips a provider score clause through the URL", () => {
    const params = setProviderScoreParam({}, "gte", "rottentomatoes", "critic_rating", "80");
    expect(params).toEqual({ provider_score_gte: "rottentomatoes:critic_rating:80" });

    const [clause] = filterClauses(params);
    expect(clause.field).toBe("provider_score");
    expect(clause.value).toEqual({
      type: "provider_score",
      value: { provider: "rottentomatoes", metric: "critic_rating", threshold: 80 },
    });
    expect(clauseLabel(clause)).toContain("80");
  });

  it("drops an incomplete provider score param", () => {
    expect(filterClauses({ provider_score_gte: "rottentomatoes:critic_rating" })).toEqual([]);
    expect(setProviderScoreParam({}, "gte", "rottentomatoes", "critic_rating", "")).toEqual({});
  });

  it("clamps the threshold to 0–100 so the URL cannot 422", () => {
    expect(setProviderScoreParam({}, "gte", "tmdb", "user_rating", "150")).toEqual({
      provider_score_gte: "tmdb:user_rating:100",
    });
  });
});
