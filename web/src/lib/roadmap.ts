/**
 * Roadmap/changelog domain model, kept out of the mock module so production
 * code owns its types; the generated API type maps into these shapes.
 */

/** Roadmap entry taxonomy — drives the icon/label per change line. */
export type RoadmapChangeKind = "added" | "improved" | "fixed";

export interface RoadmapChange {
  /** Stable identity from the release source (never the array index). */
  id: string;
  text: string;
  kind: RoadmapChangeKind;
}

/** A release/changelog entry. `releasedAt` is Unix seconds, formatted with
 *  `formatDate` at the presentation layer. */
export interface RoadmapRelease {
  version: string;
  title: string;
  releasedAt: number;
  changes: RoadmapChange[];
}
