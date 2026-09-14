/**
 * People-list sort vocabulary — the `sort`/`direction` pair the people endpoint
 * accepts, expressed as the same `field_direction` tokens the media browse
 * uses so one control serves both.
 */

import { strings } from "@/lib/strings";
import type { SortFieldOption } from "./browse-model";

export const PEOPLE_SORT_FIELDS = ["credits", "name", "recent"] as const;
export type PeopleSortField = (typeof PEOPLE_SORT_FIELDS)[number];

const PEOPLE_SORT_LABELS: Record<PeopleSortField, string> = {
  credits: strings.browse.sortCredits,
  name: strings.browse.sortName,
  recent: strings.browse.sortRecentlyCredited,
};

export const PEOPLE_SORT_OPTIONS: readonly SortFieldOption[] = PEOPLE_SORT_FIELDS.map((field) => ({
  value: field,
  label: PEOPLE_SORT_LABELS[field],
}));

export function isPeopleSortField(field: string): field is PeopleSortField {
  return (PEOPLE_SORT_FIELDS as readonly string[]).includes(field);
}

export function peopleSortFieldLabel(field: string): string {
  return isPeopleSortField(field) ? PEOPLE_SORT_LABELS[field] : field;
}

/** The default people order — most credited first. */
export const PEOPLE_DEFAULT_SORT = "credits_desc";

/**
 * Split a serialized sort list into the endpoint's `sort` + `direction`
 * query pair, using only the primary key (the people endpoint is single-key).
 */
export function peopleSortParams(sort: string): { sort: string; direction?: "asc" | "desc" } {
  const primary = sort.split(",")[0]?.trim() ?? "";
  const separator = primary.lastIndexOf("_");
  if (separator <= 0) return { sort: "credits" };
  const field = primary.slice(0, separator);
  const direction = primary.slice(separator + 1);
  if (!isPeopleSortField(field)) return { sort: "credits" };
  if (direction !== "asc" && direction !== "desc") return { sort: field };
  return { sort: field, direction };
}
