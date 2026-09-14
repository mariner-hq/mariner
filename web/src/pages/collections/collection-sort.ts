/**
 * Collections-list sort vocabulary — collections have no backend query, so the
 * cards are ordered client-side. Field names use the same `field_direction`
 * token shape as the browse sort menu so one control serves both.
 */

import { strings } from "@/lib/strings";
import type { SortFieldOption } from "@/lib/browse-model";

export const COLLECTION_SORT_FIELDS = ["name", "count"] as const;
export type CollectionSortField = (typeof COLLECTION_SORT_FIELDS)[number];

const COLLECTION_SORT_LABELS: Record<CollectionSortField, string> = {
  name: strings.browse.sortName,
  count: strings.browse.sortItemCount,
};

export const COLLECTION_SORT_OPTIONS: readonly SortFieldOption[] =
  COLLECTION_SORT_FIELDS.map((field) => ({ value: field, label: COLLECTION_SORT_LABELS[field] }));

export function isCollectionSortField(field: string): field is CollectionSortField {
  return (COLLECTION_SORT_FIELDS as readonly string[]).includes(field);
}

export function collectionSortFieldLabel(field: string): string {
  return isCollectionSortField(field) ? COLLECTION_SORT_LABELS[field] : field;
}

/** Parse the serialized token list's primary key (single-key sort). */
export function parseCollectionSort(value: string): {
  field: CollectionSortField;
  direction: "asc" | "desc";
} {
  const primary = value.split(",")[0]?.trim() ?? "";
  const separator = primary.lastIndexOf("_");
  if (separator <= 0) return { field: "name", direction: "asc" };
  const field = primary.slice(0, separator);
  if (!isCollectionSortField(field)) return { field: "name", direction: "asc" };
  return { field, direction: primary.slice(separator + 1) === "desc" ? "desc" : "asc" };
}

/** Default search state for the collections route (and links into it). */
export const COLLECTIONS_DEFAULT_SEARCH = { sort: "name_asc", view: "grid" as const };
