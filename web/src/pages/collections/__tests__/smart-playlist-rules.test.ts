import { describe, expect, it } from "vitest";
import {
  fieldSpec,
  makeClause,
  changeClauseField,
  draftToFilterNode,
  filterNodeToDraft,
  isEditableFilterNode,
  summarizeFilterNode,
  RULE_FIELD_OPTIONS,
  type RuleDraft,
} from "../smart-playlist-rules";
import { strings } from "@/lib/strings";

describe("field vocabulary", () => {
  it("exposes the full engine vocabulary in the builder", () => {
    const fields = RULE_FIELD_OPTIONS.map((option) => option.value);
    for (const field of [
      "person",
      "company",
      "network",
      "original_language",
      "country",
      "library",
      "mariner_score",
    ]) {
      expect(fields).toContain(field);
    }
  });

  it("offers inclusive bounds, not a menu of near-synonyms", () => {
    for (const field of ["year", "rating", "runtime", "release_date", "mariner_score"] as const) {
      expect(fieldSpec(field).operators).toEqual(["gte", "lte"]);
    }
  });

  it("gives each field only the criterion that makes sense for it", () => {
    expect(fieldSpec("title").operators).toEqual(["contains"]);
    expect(fieldSpec("kind").operators).toEqual(["in", "not_in"]);
    expect(fieldSpec("genre").operators).toEqual(["in", "not_in"]);
    expect(fieldSpec("content_rating").operators).toEqual(["in", "not_in"]);
    // Fixed-criterion fields render no operator control at all.
    expect(fieldSpec("added_within_days").operators).toEqual([]);
    expect(fieldSpec("watched").operators).toEqual([]);
  });

  it("keeps list fields to membership only", () => {
    for (const field of ["kind", "genre", "content_rating"] as const) {
      for (const operator of fieldSpec(field).operators) {
        expect(["in", "not_in"]).toContain(operator);
      }
    }
  });
});

describe("clause identity", () => {
  it("gives every rule its own id", () => {
    const first = makeClause("genre");
    const second = makeClause("genre");
    expect(first.id).not.toBe(second.id);
  });

  it("keeps the id when the field changes", () => {
    const clause = makeClause("genre");
    const changed = changeClauseField(clause, "year");
    expect(changed.id).toBe(clause.id);
    expect(changed.field).toBe("year");
    expect(changed.operator).toBe("gte");
  });
});

describe("draft compilation", () => {
  it("drops rules with no value, and whole groups left with none", () => {
    const draft: RuleDraft = {
      conjunction: "and",
      groups: [
        {
          id: "group-1",
          conjunction: "or",
          clauses: [
            { ...makeClause("genre"), value: { type: "text_list", value: ["g-1"] } },
            makeClause("genre"), // nothing picked — not part of the query
          ],
        },
        { id: "group-2", conjunction: "and", clauses: [makeClause("kind")] },
      ],
    };

    expect(draftToFilterNode(draft)).toEqual({
      kind: "group",
      conjunction: "and",
      children: [
        {
          kind: "group",
          conjunction: "or",
          children: [
            {
              kind: "clause",
              field: "genre",
              operator: "in",
              value: { type: "text_list", value: ["g-1"] },
            },
          ],
        },
      ],
    });
  });

  it("drops a numeric bound the user has not typed yet", () => {
    // A fresh numeric rule is an empty input, not `year >= 0`: an untouched
    // rule must not contribute a condition nobody asked for.
    const draft: RuleDraft = {
      conjunction: "and",
      groups: [{ id: "group-1", conjunction: "and", clauses: [makeClause("year")] }],
    };
    expect(draftToFilterNode(draft)).toBeNull();

    // Once a value is entered it compiles at that value.
    const typed: RuleDraft = {
      conjunction: "and",
      groups: [
        {
          id: "group-1",
          conjunction: "and",
          clauses: [{ ...makeClause("year"), value: { type: "number", value: 2010 } }],
        },
      ],
    };
    expect(draftToFilterNode(typed)).toEqual({
      kind: "group",
      conjunction: "and",
      children: [
        {
          kind: "group",
          conjunction: "and",
          children: [
            { kind: "clause", field: "year", operator: "gte", value: { type: "number", value: 2010 } },
          ],
        },
      ],
    });
  });

  it("returns null when nothing usable is set", () => {
    expect(draftToFilterNode({ conjunction: "and", groups: [] })).toBeNull();
    expect(
      draftToFilterNode({
        conjunction: "and",
        groups: [{ id: "group-1", conjunction: "and", clauses: [makeClause("genre")] }],
      }),
    ).toBeNull();
  });
});

describe("stored-rule summary", () => {
  const stored = {
    kind: "group",
    conjunction: "and",
    children: [
      { kind: "clause", field: "genre", operator: "in", value: { type: "text_list", value: ["g-1", "g-2"] } },
      { kind: "clause", field: "year", operator: "gte", value: { type: "number", value: 2010 } },
      { kind: "clause", field: "watched", operator: "eq", value: { type: "bool", value: false } },
    ],
  };

  it("resolves stored genre ids to names, never a UUID", () => {
    const summary = summarizeFilterNode(stored, {
      genreName: (id) => (id === "g-1" ? "Adventure" : id === "g-2" ? "Drama" : undefined),
    });

    expect(summary).toBe(
      [
        strings.collections.ruleFieldSummary(
          strings.collections.ruleFieldLabels.genre,
          strings.collections.operatorLabels.in,
          "Adventure, Drama",
        ),
        strings.collections.ruleFieldSummary(
          strings.collections.ruleFieldLabels.year,
          strings.collections.operatorLabels.gte,
          "2010",
        ),
        strings.collections.ruleWatched(false),
      ].join(` ${strings.collections.ruleConjunction("and")} `),
    );
    expect(summary).not.toContain("g-1");
  });

  it("resolves library-type tokens through their labels", () => {
    const summary = summarizeFilterNode(
      { kind: "clause", field: "kind", operator: "in", value: { type: "text_list", value: ["movie"] } },
      {},
    );

    expect(summary).toBe(
      strings.collections.ruleFieldSummary(
        strings.collections.ruleFieldLabels.kind,
        strings.collections.operatorLabels.in,
        strings.collections.ruleValues([strings.libraryTypes.movie]),
      ),
    );
  });

  it("falls back to the stored token when there is nothing to resolve it with", () => {
    const [genre] = summarizeFilterNode(
      { kind: "clause", field: "genre", operator: "in", value: { type: "text_list", value: ["g-9"] } },
      {},
    ).split(" ");

    expect(genre).toBe(strings.collections.ruleFieldLabels.genre);
    expect(
      summarizeFilterNode(
        { kind: "clause", field: "genre", operator: "in", value: { type: "text_list", value: ["g-9"] } },
        {},
      ),
    ).toContain("g-9");
  });
});

describe("filterNodeToDraft", () => {
  it("rebuilds an editable draft from a stored tree", () => {
    const stored = {
      kind: "group",
      conjunction: "and",
      children: [
        {
          kind: "group",
          conjunction: "and",
          children: [
            { kind: "clause", field: "company", operator: "contains", value: { type: "text", value: "A24" } },
          ],
        },
      ],
    };
    const draft = filterNodeToDraft(stored);
    expect(draft.groups).toHaveLength(1);
    const [clause] = draft.groups[0].clauses;
    expect(clause.field).toBe("company");
    expect(clause.value).toEqual({ type: "text", value: "A24" });
  });

  it("returns a fresh draft for a null or unreadable tree", () => {
    expect(filterNodeToDraft(null).groups).toHaveLength(1);
    expect(filterNodeToDraft({ kind: "clause" }).groups).toHaveLength(1);
  });
});

describe("isEditableFilterNode", () => {
  it("accepts the two-level tree the builder can render", () => {
    expect(
      isEditableFilterNode({
        kind: "group",
        conjunction: "and",
        children: [
          {
            kind: "group",
            conjunction: "and",
            children: [
              { kind: "clause", field: "company", operator: "contains", value: { type: "text", value: "A24" } },
            ],
          },
          { kind: "clause", field: "year", operator: "gte", value: { type: "number", value: 2010 } },
        ],
      }),
    ).toBe(true);
  });

  it("refuses a root clause the builder would flatten to an empty tree", () => {
    expect(
      isEditableFilterNode({
        kind: "clause",
        field: "year",
        operator: "gte",
        value: { type: "number", value: 2010 },
      }),
    ).toBe(false);
  });

  it("refuses a clause it cannot round-trip", () => {
    expect(
      isEditableFilterNode({
        kind: "group",
        conjunction: "and",
        children: [
          { kind: "clause", field: "not_a_field", operator: "gte", value: { type: "number", value: 1 } },
        ],
      }),
    ).toBe(false);
  });

  it("refuses a deeper tree than the two-level builder", () => {
    expect(
      isEditableFilterNode({
        kind: "group",
        children: [
          {
            kind: "group",
            children: [{ kind: "group", children: [] }],
          },
        ],
      }),
    ).toBe(false);
  });
});
