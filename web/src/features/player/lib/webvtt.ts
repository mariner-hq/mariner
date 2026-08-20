/** Minimal WebVTT parsing for the player's custom subtitle renderer. */

/** One parsed WebVTT cue in seconds. */
export interface VttCue {
  start: number;
  end: number;
  text: string;
}

/** Parse a WebVTT document into cues (timing line + following text lines).
 *  Styled blocks (STYLE/REGION/NOTE), cue ids, and inline cue tags are
 *  skipped — the renderer only needs timings and plain text. */
export function parseWebVtt(text: string): VttCue[] {
  const cues: VttCue[] = [];
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const arrow = line.indexOf("-->");
    if (arrow === -1) continue;
    const start = parseTimestamp(line.slice(0, arrow));
    const end = parseTimestamp(line.slice(arrow + 3));
    if (start == null || end == null) continue;
    // The cue payload: following lines until a blank line or the next
    // timing line.
    const payload: string[] = [];
    for (let j = i + 1; j < lines.length; j++) {
      const next = lines[j];
      if (next.trim() === "" || next.includes("-->")) break;
      payload.push(next);
      i = j;
    }
    cues.push({ start, end, text: cleanCueText(payload.join("\n")) });
  }
  return cues;
}

/** `HH:MM:SS.mmm` / `MM:SS.mmm` → seconds. */
function parseTimestamp(raw: string): number | null {
  const match = /(?:(\d{1,2}):)?(\d{2}):(\d{2})[.,](\d{1,3})/.exec(raw);
  if (!match) return null;
  const hours = match[1] ? Number(match[1]) : 0;
  const ms = Number(match[4].padEnd(3, "0"));
  return hours * 3600 + Number(match[2]) * 60 + Number(match[3]) + ms / 1000;
}

/** Strip inline cue tags (`<b>`, `<c.class>`, `<v Name>`, …) and decode the
 *  common HTML entities WebVTT uses. */
function cleanCueText(text: string): string {
  return text
    .replace(/<[^>]*>/g, "")
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&nbsp;/g, " ");
}
