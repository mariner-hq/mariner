import type { components } from "@/types/api";

type MetadataHealthGroupResponse = components["schemas"]["MetadataHealthGroupResponse"];

/** Combine two metadata subgroups (e.g. fallback + missing-metadata) into one,
 *  deduping by id so a row never renders twice. Counts are summed but the
 *  overlap that was deduped is subtracted, so the badge matches the rows shown
 *  (an item in both buckets is one row, not two). The server may cap `items`
 *  below the true total, so the count can still exceed the visible rows. */
export function mergeGroups(
  a: MetadataHealthGroupResponse,
  b: MetadataHealthGroupResponse,
): MetadataHealthGroupResponse {
  const seen = new Set<string>();
  const items: MetadataHealthGroupResponse["items"] = [];
  let duplicated = 0;
  for (const entry of [...a.items, ...b.items]) {
    if (seen.has(entry.id)) {
      duplicated += 1;
      continue;
    }
    seen.add(entry.id);
    items.push(entry);
  }
  return { count: a.count + b.count - duplicated, items };
}
