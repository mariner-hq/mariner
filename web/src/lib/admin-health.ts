import type { components } from "@/types/api";

type MetadataHealthGroupResponse = components["schemas"]["MetadataHealthGroupResponse"];

/** Combine two metadata subgroups (e.g. fallback + missing-metadata) into one,
 *  deduping by id so a row never renders twice. Counts are summed. */
export function mergeGroups(
  a: MetadataHealthGroupResponse,
  b: MetadataHealthGroupResponse,
): MetadataHealthGroupResponse {
  const seen = new Set<string>();
  const items: MetadataHealthGroupResponse["items"] = [];
  for (const entry of [...a.items, ...b.items]) {
    if (seen.has(entry.id)) continue;
    seen.add(entry.id);
    items.push(entry);
  }
  return { count: a.count + b.count, items };
}
