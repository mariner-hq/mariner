import { describe, expect, it } from "vitest";
import {
  candidateTypeLabel,
  displayTitle,
  parsePendingBucket,
  parsePendingType,
  searchQueryForRow,
  toApiFilter,
  toTarget,
  type PendingRow,
} from "../lib/media-health";

const PATH_ONLY: PendingRow = {
  id: "movie-1",
  kind: "item",
  title: "/movies/Some.File.Name.mkv",
  path: "/movies/Some.File.Name.mkv",
  library_id: "lib-1",
  library_name: "Movies",
  media_type: "movie",
  bucket: "missing",
  reason: null,
};

const SHOW: PendingRow = {
  id: "show-1",
  kind: "show",
  title: "Example Show",
  path: null,
  library_id: "lib-2",
  library_name: "TV",
  media_type: "tv",
  bucket: "needs_review",
  reason: "missing poster",
};

describe("media-health helpers", () => {
  it("infers a readable item name from a path-only title", () => {
    expect(displayTitle(PATH_ONLY)).toBe("Some File Name");
    expect(searchQueryForRow(PATH_ONLY)).toBe("Some File Name");
  });

  it("keeps a matched title and the show title", () => {
    expect(displayTitle({ ...PATH_ONLY, title: "The Message" })).toBe("The Message");
    expect(displayTitle(SHOW)).toBe("Example Show");
  });

  it("maps provider media types to user-facing labels", () => {
    expect(candidateTypeLabel("movie")).toBe("Movie");
    expect(candidateTypeLabel("tv")).toBe("TV show");
    expect(candidateTypeLabel("music")).toBe("music");
  });

  it("maps the table filters to the API filter", () => {
    expect(toApiFilter({ type: "", libraryId: "", bucket: "" })).toEqual({});
    expect(
      toApiFilter({ type: "tv", libraryId: "lib-2", bucket: "needs_review" }),
    ).toEqual({ kind: "tv", library_id: "lib-2", bucket: "needs_review" });
  });

  it("maps a row to a typed target and parses filter values", () => {
    expect(toTarget(PATH_ONLY)).toEqual({ kind: "item", id: "movie-1" });
    expect(parsePendingType("tv")).toBe("tv");
    expect(parsePendingType("nope")).toBe("");
    expect(parsePendingBucket("fallback")).toBe("fallback");
    expect(parsePendingBucket("nope")).toBe("");
  });
});
