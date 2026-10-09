import type { components } from "@/types/api";

type MarkersResponse = components["schemas"]["MarkersResponse"];

/** One embedded chapter, in content time. */
export interface Chapter {
  id: string;
  startSeconds: number;
  /** Null for point-like chapters that carry no end. */
  endSeconds: number | null;
  /** The file's chapter title, when present. */
  title: string | null;
}

/** The item's embedded chapters in start order. The markers response orders
 *  chapters after intro/credits (kind precedence), not by start, so a browse
 *  surface must filter and re-sort. */
export function selectChapters(markers: MarkersResponse | null): Chapter[] {
  if (!markers) return [];
  return markers.markers
    .filter((marker) => marker.kind === "chapter")
    .map((marker) => ({
      id: marker.id,
      startSeconds: marker.start_seconds,
      endSeconds: marker.end_seconds ?? null,
      title: marker.title ?? null,
    }))
    .sort((a, b) => a.startSeconds - b.startSeconds);
}

/** Index of the chapter containing `position`, or -1 before the first one. */
export function activeChapterIndex(chapters: Chapter[], position: number): number {
  let active = -1;
  for (let index = 0; index < chapters.length; index += 1) {
    if (position >= chapters[index].startSeconds) active = index;
    else break;
  }
  return active;
}
