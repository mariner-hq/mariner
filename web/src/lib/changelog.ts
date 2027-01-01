export interface Release {
  version: string;
  date?: string;
  sections: { heading: string; paragraphs: string[]; bullets: string[] }[];
}

/** Read the repository's newest-first Keep a Changelog format as plain text.
 * Split at every level-two heading so Unreleased never leaks into a release. */
export function parseChangelog(source: string): Release[] {
  const releases: Release[] = [];
  for (const entry of source.replaceAll("\r\n", "\n").split(/^## /m).slice(1)) {
    const [header, ...lines] = entry.split("\n");
    const match = header?.trim().match(/^\[(\d+\.\d+\.\d+)\](?::? (\d{4}-\d{2}-\d{2}))?$/);
    const version = match?.[1];
    if (!version) continue;
    const date = match?.[2];
    if (date && (!Number.isFinite(Date.parse(date)) || new Date(date).toISOString().slice(0, 10) !== date)) {
      throw new Error(`Invalid changelog date for ${version}: ${date}`);
    }
    const sections: Release["sections"] = [];
    for (const block of lines.join("\n").split(/(?=^### )/m)) {
      const heading = /^### (.+)$/m.exec(block)?.[1]?.trim() ?? "";
      const body = block.replace(/^### .+$/m, "").replace(/`([^`\n]+)`/g, "$1").trim();
      if (!body) continue;
      const [intro, ...items] = body.split(/^- /m);
      const paragraphs = intro?.trim().split(/\n\n+/).filter(Boolean) ?? [];
      const bullets = items.map((item) => item.trim().replace(/\n\s*/g, " "));
      sections.push({ heading, paragraphs, bullets });
    }
    if (sections.length) releases.push({ version, date, sections });
  }
  return releases;
}
