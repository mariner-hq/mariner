import { describe, expect, it } from "vitest";
import { parseWebVtt } from "@/lib/webvtt";

describe("parseWebVtt", () => {
  it("parses cue timings and multi-line payloads", () => {
    const cues = parseWebVtt(`WEBVTT

1
00:00:01.000 --> 00:00:04.000 align:start
Hello there
world

00:01:30.500 --> 00:01:35.250
Second cue
`);

    expect(cues).toEqual([
      { start: 1, end: 4, text: "Hello there\nworld" },
      { start: 90.5, end: 95.25, text: "Second cue" },
    ]);
  });

  it("handles minutes-only timestamps and strips inline tags", () => {
    const cues = parseWebVtt(`WEBVTT

00:12.000 --> 00:15.000
<c.red>Colored</c> &amp; <b>bold</b>

00:20.000 --> 00:21.000
<v Narrator>Voice line
`);

    expect(cues).toHaveLength(2);
    expect(cues[0].start).toBe(12);
    expect(cues[0].text).toBe("Colored & bold");
    expect(cues[1].text).toBe("Voice line");
  });

  it("skips STYLE/NOTE blocks and returns nothing for junk", () => {
    const cues = parseWebVtt(`WEBVTT

STYLE
::cue { color: red }

NOTE this is a comment

00:00:02.000 --> 00:00:03.000
Hi
`);
    expect(cues).toEqual([{ start: 2, end: 3, text: "Hi" }]);
    expect(parseWebVtt("not a vtt at all")).toEqual([]);
  });
});
