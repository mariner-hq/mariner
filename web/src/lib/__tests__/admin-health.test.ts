import { describe, expect, it } from "vitest";
import { mergeGroups } from "@/lib/admin-health";
import type { components } from "@/types/api";

type MetadataHealthGroupResponse = components["schemas"]["MetadataHealthGroupResponse"];

function group(
  count: number,
  items: Array<{ id: string; title: string; media_type: string; path?: string | null }>,
): MetadataHealthGroupResponse {
  return { count, items: items.map(({ path, ...rest }) => ({ ...rest, path: path ?? null })) };
}

describe("mergeGroups", () => {
  it("sums counts and concatenates disjoint items", () => {
    const a = group(2, [
      { id: "a1", title: "One", media_type: "movie", path: "/media/a1.mkv" },
      { id: "a2", title: "Two", media_type: "music", path: "/media/a2.mp3" },
    ]);
    const b = group(1, [{ id: "b1", title: "Three", media_type: "tv" }]);
    expect(mergeGroups(a, b)).toEqual({
      count: 3,
      items: [
        { id: "a1", title: "One", media_type: "movie", path: "/media/a1.mkv" },
        { id: "a2", title: "Two", media_type: "music", path: "/media/a2.mp3" },
        { id: "b1", title: "Three", media_type: "tv", path: null },
      ],
    });
  });

  it("dedups by id, keeping the first occurrence, and does not double-count", () => {
    const a = group(1, [{ id: "dup", title: "First", media_type: "movie", path: "/media/f.mkv" }]);
    const b = group(1, [{ id: "dup", title: "Second", media_type: "movie", path: "/media/s.mkv" }]);
    const result = mergeGroups(a, b);
    expect(result.count).toBe(1);
    expect(result.items).toHaveLength(1);
    expect(result.items[0].title).toBe("First");
    expect(result.items[0].path).toBe("/media/f.mkv");
  });
});
