import { strings } from "@/lib/strings";
import type { SmartPlaylistRulePayload } from "@/hooks/use-smart-playlists";

export type RuleField = SmartPlaylistRulePayload["field"];
export type RuleOperator = "in" | "not_in" | "eq" | "gt" | "gte" | "lt" | "lte" | "not_eq";

export interface RuleRow {
  id: string;
  field: RuleField;
  operator: RuleOperator;
  /** Raw input; parsed into the typed payload at submit. */
  value: string;
}

/** Stable per-row ids — the rule list is add/remove by design, so index keys
 *  would reuse DOM and misbehave on removal (ADR-053). The seed makes ids
 *  unique across HMR (a plain counter would restart and collide). */
const RULE_ID_SEED = Math.random().toString(36).slice(2, 8);
let nextRuleId = 0;
export function makeRule(): RuleRow {
  nextRuleId += 1;
  return { id: `rule-${RULE_ID_SEED}-${nextRuleId}`, field: "genre", operator: "in", value: "" };
}

/** The operators each field accepts — the backend rejects anything else
 *  (unknown `field`/`operator` is a 422), so only valid combos are offered. */
export const OPERATORS_BY_FIELD: Record<RuleField, RuleOperator[]> = {
  genre: ["in", "not_in"],
  year: ["eq", "gt", "gte", "lt", "lte"],
  rating: ["eq", "gt", "gte", "lt", "lte"],
  added_within_days: [],
  watched: [],
  library_type: ["eq", "not_eq"],
  title: [],
};

/** Numeric fields get a number input; everything else is text or a select. */
export const NUMBER_FIELDS: RuleField[] = ["year", "rating", "added_within_days"];

export const WATCHED_OPTIONS = [
  { value: "yes", label: strings.collections.watchedYes },
  { value: "no", label: strings.collections.watchedNo },
] as const;

export const TYPE_OPTIONS = [
  { value: "movie", label: strings.collections.typeMovie },
  { value: "tv", label: strings.collections.typeTv },
  { value: "music", label: strings.collections.typeMusic },
  { value: "other", label: strings.collections.typeOther },
] as const;

export const SORT_OPTIONS = [
  "added_desc",
  "added_asc",
  "rating_desc",
  "rating_asc",
  "year_desc",
  "year_asc",
  "title_asc",
] as const;

/** Parse a draft row into the typed payload the API expects. */
export function buildRule(rule: RuleRow): SmartPlaylistRulePayload {
  switch (rule.field) {
    case "genre":
      return {
        field: "genre",
        operator: rule.operator as "in" | "not_in",
        value: rule.value
          .split(",")
          .map((part) => part.trim())
          .filter(Boolean),
      };
    case "year":
    case "rating":
      return {
        field: rule.field,
        operator: rule.operator as "eq" | "gt" | "gte" | "lt" | "lte",
        value: Number(rule.value),
      };
    case "added_within_days":
      return { field: "added_within_days", value: Number(rule.value) };
    case "watched":
      return { field: "watched", value: rule.value === "yes" };
    case "library_type":
      return { field: "library_type", operator: rule.operator as "eq" | "not_eq", value: rule.value };
    case "title":
      return { field: "title", value: rule.value.trim() };
  }
}
