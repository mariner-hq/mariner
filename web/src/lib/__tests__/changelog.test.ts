import { expect, it } from "vitest";
import { parseChangelog } from "@/lib/changelog";

it("keeps summaries, wrapped bullets and upgrade paragraphs without publishing drafts", () => {
  const source = `# Changelog
## [Unreleased]
### Added
- Draft
## [2.0.0]
Summary
### Changed
- One
  change
- Another
### Upgrade notes
Back up first.

Restart.
## [1.0.0]: 2026-12-01
### Added
- Playback`;
  expect(parseChangelog(source.replaceAll("\n", "\r\n"))).toEqual([
    {
      version: "2.0.0",
      sections: [
        { heading: "", paragraphs: ["Summary"], bullets: [] },
        { heading: "Changed", paragraphs: [], bullets: ["One change", "Another"] },
        { heading: "Upgrade notes", paragraphs: ["Back up first.", "Restart."], bullets: [] },
      ],
    },
    {
      version: "1.0.0",
      date: "2026-12-01",
      sections: [{ heading: "Added", paragraphs: [], bullets: ["Playback"] }],
    },
  ]);
});

it("returns an empty list for a draft-only file", () => {
  expect(parseChangelog("## [Unreleased]\n- Pending")).toEqual([]);
});

it("rejects impossible release dates before they can reach the date formatter", () => {
  expect(() => parseChangelog("## [1.0.0]: 2026-02-30\n- Playback")).toThrow("Invalid changelog date");
});
