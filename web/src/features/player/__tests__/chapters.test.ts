import { describe, expect, it } from "vitest";
import type { components } from "@/types/api";
import { activeChapterIndex, selectChapters } from "@/features/player/lib/chapters";

type MarkersResponse = components["schemas"]["MarkersResponse"];

function markers(
  list: { kind: string; start: number; end?: number | null; title?: string | null }[],
): MarkersResponse {
  return {
    analysis_status: "completed",
    markers: list.map((marker, index) => ({
      id: String(index),
      kind: marker.kind,
      start_seconds: marker.start,
      end_seconds: marker.end ?? null,
      source: "embedded",
      title: marker.title ?? null,
    })),
  };
}

describe("selectChapters", () => {
  it("keeps only chapters and sorts them by start time", () => {
    const chapters = selectChapters(
      markers([
        { kind: "chapter", start: 300, title: "Third" },
        { kind: "intro", start: 0 },
        { kind: "chapter", start: 0, title: "First" },
        { kind: "credits", start: 600 },
        { kind: "chapter", start: 120, title: "Second" },
      ]),
    );

    expect(chapters.map((chapter) => chapter.title)).toEqual(["First", "Second", "Third"]);
    expect(chapters.map((chapter) => chapter.startSeconds)).toEqual([0, 120, 300]);
  });

  it("returns an empty list when markers are absent or carry no chapters", () => {
    expect(selectChapters(null)).toEqual([]);
    expect(selectChapters(markers([{ kind: "intro", start: 0 }]))).toEqual([]);
  });
});

describe("activeChapterIndex", () => {
  const chapters = [
    { id: "a", startSeconds: 0, endSeconds: 90, title: null },
    { id: "b", startSeconds: 90, endSeconds: null, title: null },
  ];

  it("returns -1 before the first chapter starts", () => {
    const late = [{ id: "x", startSeconds: 10, endSeconds: null, title: null }];
    expect(activeChapterIndex(late, 5)).toBe(-1);
    expect(activeChapterIndex([], 0)).toBe(-1);
  });

  it("returns the chapter containing the playhead", () => {
    expect(activeChapterIndex(chapters, 0)).toBe(0);
    expect(activeChapterIndex(chapters, 89.9)).toBe(0);
    expect(activeChapterIndex(chapters, 90)).toBe(1);
  });
});
