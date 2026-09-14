/**
 * Smart-playlist rule model — a two-level AND/OR tree built from the shared
 * browse clause vocabulary. The builder edits a draft; saving compiles it
 * to the same `FilterNode` a live browse sends, so a playlist and a live
 * listing can express exactly the same query.
 */

import { LIBRARY_TYPE_LABELS } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { clauseId } from "@/lib/browse-model";
import type { SmartPlaylistRules } from "@/hooks/use-smart-playlists";
import type {
  FilterClause,
  FilterField,
  FilterLookups,
  FilterOperator,
  FilterValue,
} from "@/lib/browse-model";

export type Conjunction = "and" | "or";

/** One group of clauses combined by `conjunction`. */
export interface RuleGroup {
  id: string;
  conjunction: Conjunction;
  clauses: FilterClause[];
}

/** The builder's draft: groups combined by the top-level conjunction. */
export interface RuleDraft {
  conjunction: Conjunction;
  groups: RuleGroup[];
}

/** How a field's value is edited. */
export type FilterControl = "text" | "number" | "float" | "bool" | "list";

interface FieldSpec {
  field: FilterField;
  label: string;
  control: FilterControl;
  /** Operators offered; empty means the field has a fixed comparison. */
  operators: FilterOperator[];
}

/**
 * The operators each field may use. A field offers the criterion that means
 * what a user expects and nothing more: numeric fields are inclusive
 * bounds ("at least" / "at most"), so `year > 2000` vs `year >= 2000` is not
 * a choice anyone should have to reason about.
 */
const FIELD_SPECS: readonly FieldSpec[] = [
  {
    field: "title",
    label: strings.collections.ruleFieldLabels.title,
    control: "text",
    operators: ["contains"],
  },
  { field: "kind", label: strings.collections.ruleFieldLabels.kind, control: "list", operators: ["in", "not_in"] },
  { field: "genre", label: strings.collections.ruleFieldLabels.genre, control: "list", operators: ["in", "not_in"] },
  {
    field: "year",
    label: strings.collections.ruleFieldLabels.year,
    control: "number",
    operators: ["gte", "lte"],
  },
  {
    field: "rating",
    label: strings.collections.ruleFieldLabels.rating,
    control: "float",
    operators: ["gte", "lte"],
  },
  {
    field: "runtime",
    label: strings.collections.ruleFieldLabels.runtime,
    control: "number",
    operators: ["gte", "lte"],
  },
  {
    field: "release_date",
    label: strings.collections.ruleFieldLabels.release_date,
    control: "number",
    operators: ["gte", "lte"],
  },
  {
    field: "added_within_days",
    label: strings.collections.ruleFieldLabels.added_within_days,
    control: "number",
    operators: [],
  },
  {
    field: "content_rating",
    label: strings.collections.ruleFieldLabels.content_rating,
    control: "list",
    operators: ["in", "not_in"],
  },
  {
    field: "watched",
    label: strings.collections.ruleFieldLabels.watched,
    control: "bool",
    operators: [],
  },
];

export function fieldSpec(field: FilterField): FieldSpec {
  return FIELD_SPECS.find((spec) => spec.field === field) ?? FIELD_SPECS[0];
}

export const RULE_FIELD_OPTIONS = FIELD_SPECS.map((spec) => ({ value: spec.field, label: spec.label }));

/** A fresh clause for a field, with its default operator and empty value.
 *  Each clause gets its own identity — two rules on the same field must never
 *  share one, or editing one would edit both. */
export function makeClause(field: FilterField = "genre"): FilterClause {
  const spec = fieldSpec(field);
  return {
    id: clauseId(),
    field,
    operator: spec.operators[0] ?? "eq",
    value: emptyValue(spec.control),
  };
}

/** Re-clause when the field changes — operator and value reset together. */
export function changeClauseField(clause: FilterClause, field: FilterField): FilterClause {
  return { ...makeClause(field), id: clause.id };
}

/** A fresh, still-empty value for one control. Numbers start `NaN` (an empty
 *  input) rather than `0`, so an untouched rule contributes nothing. */
function emptyValue(control: FilterControl): FilterValue {
  switch (control) {
    case "number":
      return { type: "number", value: Number.NaN };
    case "float":
      return { type: "float", value: Number.NaN };
    case "bool":
      return { type: "bool", value: false };
    case "list":
      return { type: "text_list", value: [] };
    case "text":
      return { type: "text", value: "" };
  }
}

/** Whether a clause is complete enough to contribute to the query. */
function clauseHasValue(clause: FilterClause): boolean {
  switch (clause.value.type) {
    case "text":
      return clause.value.value.trim().length > 0;
    case "number":
    case "float":
      return Number.isFinite(clause.value.value);
    case "bool":
      return true;
    case "text_list":
      return clause.value.value.length > 0;
  }
}

let groupSeed = 0;
/** A stable group id (the list is add/remove by design, ADR-053). */
export function groupId(): string {
  groupSeed += 1;
  return `group-${groupSeed}-${Math.random().toString(36).slice(2, 6)}`;
}

/** A fresh draft with one empty group. */
export function emptyDraft(): RuleDraft {
  return { conjunction: "and", groups: [{ id: groupId(), conjunction: "and", clauses: [makeClause()] }] };
}

/**
 * Compile the draft into the API's `FilterNode`. Empty clauses are dropped;
 * a draft with nothing usable returns `null` (match everything).
 */
export function draftToFilterNode(draft: RuleDraft): SmartPlaylistRules {
  const groups = draft.groups
    .map((group) => ({ ...group, clauses: group.clauses.filter(clauseHasValue) }))
    .filter((group) => group.clauses.length > 0);
  if (groups.length === 0) return null;
  return {
    kind: "group",
    conjunction: draft.conjunction,
    children: groups.map((group) => ({
      kind: "group",
      conjunction: group.conjunction,
      children: group.clauses.map((clause) => ({
        kind: "clause",
        field: clause.field,
        operator: clause.operator,
        value: clause.value,
      })),
    })),
  };
}

/** The display label for a stored field name (falls back to the raw string). */
function storedFieldLabel(field: string): string {
  const labels: Record<string, string | undefined> = strings.collections.ruleFieldLabels;
  return labels[field] ?? field;
}

/**
 * The stored values of a list clause, as a reader recognizes them: genres are
 * stored as ids and types as tokens, so both are resolved for display.
 */
function storedListValues(field: string, values: string[], lookups: FilterLookups): string[] {
  if (field === "genre") return values.map((id) => lookups.genreName?.(id) ?? id);
  const typeLabels: Record<string, string | undefined> = LIBRARY_TYPE_LABELS;
  if (field === "kind") return values.map((kind) => typeLabels[kind] ?? kind);
  return values;
}

/** One stored clause → a one-line summary; untyped JSON is parsed defensively. */
function summarizeClause(
  field: unknown,
  operator: unknown,
  value: unknown,
  lookups: FilterLookups,
): string {
  if (typeof field !== "string") return "";
  const label = storedFieldLabel(field);
  const operators: Record<string, string | undefined> = strings.collections.operatorLabels;
  const operatorLabel = typeof operator === "string" ? operators[operator] ?? null : null;

  if (typeof value !== "object" || value === null) return "";
  const tagged = value as { type?: unknown; value?: unknown };
  switch (tagged.type) {
    case "bool":
      return typeof tagged.value === "boolean" && field === "watched"
        ? strings.collections.ruleWatched(tagged.value)
        : "";
    case "text_list": {
      const values = Array.isArray(tagged.value)
        ? tagged.value.filter((entry): entry is string => typeof entry === "string")
        : [];
      return strings.collections.ruleFieldSummary(
        label,
        operatorLabel,
        strings.collections.ruleValues(storedListValues(field, values, lookups)),
      );
    }
    case "text":
    case "number":
    case "float":
      if (field === "added_within_days" && typeof tagged.value === "number") {
        return strings.collections.ruleAdded(tagged.value);
      }
      return strings.collections.ruleFieldSummary(label, operatorLabel, String(tagged.value));
    default:
      return "";
  }
}

/**
 * A stored `FilterNode` tree → a readable summary. Clause text joins with the
 * group's conjunction (`and`/`or`), so nested groups read as sentences.
 *
 * Values that are stored as ids (genres) or tokens (library types) are
 * resolved through `lookups` — a stored rule must never read as a UUID.
 */
export function summarizeFilterNode(node: unknown, lookups: FilterLookups = {}): string {
  if (node === null || node === undefined) return strings.collections.matchesEverything;
  if (typeof node !== "object") return "";
  const record = node as Record<string, unknown>;
  if (record.kind === "clause") {
    return summarizeClause(record.field, record.operator, record.value, lookups);
  }
  if (record.kind === "group") {
    const children = Array.isArray(record.children) ? record.children : [];
    const parts = children
      .map((child) => summarizeFilterNode(child, lookups))
      .filter((part) => part.length > 0);
    if (parts.length === 0) return strings.collections.matchesEverything;
    const conjunction = record.conjunction === "or" ? "or" : "and";
    return parts.join(` ${strings.collections.ruleConjunction(conjunction)} `);
  }
  return "";
}
