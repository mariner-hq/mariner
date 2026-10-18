/**
 * Smart-playlist rule model — a two-level AND/OR tree built from the shared
 * browse clause vocabulary. The builder edits a draft; saving compiles it
 * to the same `FilterNode` a live browse sends, so a playlist and a live
 * listing can express exactly the same query.
 */

import { LIBRARY_TYPE_LABELS } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { clauseId, DEFAULT_PROVIDER_SCORE, FILTER_FIELDS } from "@/lib/browse-model";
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
export type FilterControl =
  | "text"
  | "number"
  | "float"
  | "bool"
  | "list"
  | "person"
  | "provider_score";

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
    field: "mariner_score",
    label: strings.collections.ruleFieldLabels.mariner_score,
    control: "number",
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
    field: "library",
    label: strings.collections.ruleFieldLabels.library,
    control: "list",
    operators: ["in", "not_in"],
  },
  {
    field: "person",
    label: strings.collections.ruleFieldLabels.person,
    control: "person",
    operators: ["in", "not_in"],
  },
  {
    field: "company",
    label: strings.collections.ruleFieldLabels.company,
    control: "text",
    operators: ["contains"],
  },
  {
    field: "network",
    label: strings.collections.ruleFieldLabels.network,
    control: "text",
    operators: ["contains"],
  },
  {
    field: "original_language",
    label: strings.collections.ruleFieldLabels.original_language,
    control: "text",
    operators: ["eq"],
  },
  {
    field: "country",
    label: strings.collections.ruleFieldLabels.country,
    control: "text",
    operators: ["eq"],
  },
  {
    field: "provider_score",
    label: strings.collections.ruleFieldLabels.provider_score,
    control: "provider_score",
    operators: ["gte", "lte"],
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
    case "person":
      return { type: "text_list", value: [] };
    case "provider_score":
      // Empty threshold is `NaN` (an untouched rule contributes nothing).
      return {
        type: "provider_score",
        value: {
          provider: DEFAULT_PROVIDER_SCORE.provider,
          metric: DEFAULT_PROVIDER_SCORE.metric,
          threshold: Number.NaN,
        },
      };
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
    case "provider_score":
      return (
        clause.value.value.provider.length > 0 &&
        clause.value.value.metric.length > 0 &&
        Number.isFinite(clause.value.value.threshold)
      );
  }
}

let groupSeed = 0;
/** A stable group id. */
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
  if (field === "library") return values.map((id) => lookups.libraryName?.(id) ?? id);
  if (field === "person") return values.map((id) => lookups.personName?.(id) ?? id);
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
    case "provider_score": {
      const score = tagged.value as { provider?: unknown; metric?: unknown; threshold?: unknown };
      if (typeof score.provider !== "string" || typeof score.threshold !== "number") return "";
      const metric = typeof score.metric === "string" ? score.metric : "";
      return strings.collections.ruleFieldSummary(
        label,
        operatorLabel,
        `${score.provider} ${metric} ${score.threshold}`,
      );
    }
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

/**
 * Rebuild an editable draft from a stored rule tree — the inverse of
 * `draftToFilterNode`. Stored rules are untyped JSON, so every node is parsed
 * defensively; an unreadable node is dropped rather than corrupting the draft.
 * Used when editing an existing playlist (the builder hydrates from it).
 */
export function filterNodeToDraft(node: SmartPlaylistRules): RuleDraft {
  const root = asRecord(node);
  if (!root || root.kind !== "group") return emptyDraft();
  const children = Array.isArray(root.children) ? root.children : [];

  const groups: RuleGroup[] = [];
  for (const child of children) {
    const record = asRecord(child);
    if (!record) continue;
    if (record.kind === "group") {
      const clauses = toClauses(record.children);
      if (clauses.length > 0) {
        groups.push({
          id: groupId(),
          conjunction: record.conjunction === "or" ? "or" : "and",
          clauses,
        });
      }
    } else if (record.kind === "clause") {
      const clause = toClause(record);
      if (clause) groups.push({ id: groupId(), conjunction: "and", clauses: [clause] });
    }
  }

  if (groups.length === 0) return emptyDraft();
  return { conjunction: root.conjunction === "or" ? "or" : "and", groups };
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null ? (value as Record<string, unknown>) : null;
}

function toClauses(value: unknown): FilterClause[] {
  const children = Array.isArray(value) ? value : [];
  const clauses: FilterClause[] = [];
  for (const child of children) {
    const record = asRecord(child);
    if (!record) continue;
    if (record.kind === "clause") {
      const clause = toClause(record);
      if (clause) clauses.push(clause);
    } else if (record.kind === "group") {
      // The builder is two-level (root → groups → clauses); `isEditableFilterNode`
      // blocks editing a deeper tree, so this only runs on representable input.
      clauses.push(...toClauses(record.children));
    }
  }
  return clauses;
}

/**
 * Whether a stored tree fits the two-level builder (root → groups → clauses).
 * A deeper tree has boolean structure the builder cannot render; editing it
 * would flatten a nested operator, so the edit page refuses instead.
 */
export function isEditableFilterNode(node: SmartPlaylistRules): boolean {
  const root = asRecord(node);
  if (!root || root.kind !== "group") return false;
  const children = Array.isArray(root.children) ? root.children : [];
  return children.every((child) => {
    const record = asRecord(child);
    if (!record) return false;
    // A root-level clause is representable (the builder wraps it in a group),
    // but only when it parses — otherwise `filterNodeToDraft` would drop it and
    // a save would silently truncate the stored rule set.
    if (record.kind === "clause") return toClause(record) !== null;
    if (record.kind !== "group") return false;
    const grandchildren = Array.isArray(record.children) ? record.children : [];
    return grandchildren.every((grandchild) => {
      const clause = asRecord(grandchild);
      return clause !== null && clause.kind === "clause" && toClause(clause) !== null;
    });
  });
}

/** The person ids a stored rule tree references — resolved to names for display
 *  by the summary and the edit builder. */
export function personIdsInFilterNode(node: unknown): string[] {
  const ids = new Set<string>();
  const walk = (value: unknown): void => {
    const record = asRecord(value);
    if (!record) return;
    if (record.kind === "clause" && record.field === "person") {
      const tagged = asRecord(record.value);
      if (tagged?.type === "text_list" && Array.isArray(tagged.value)) {
        for (const id of tagged.value) {
          if (typeof id === "string") ids.add(id);
        }
      }
      return;
    }
    if (Array.isArray(record.children)) record.children.forEach(walk);
  };
  walk(node);
  return [...ids];
}

function toClause(record: Record<string, unknown>): FilterClause | null {
  const field = typeof record.field === "string" ? record.field : "";
  if (!(FILTER_FIELDS as readonly string[]).includes(field)) return null;
  const operator = typeof record.operator === "string" ? record.operator : "";
  const value = toValue(record.value);
  if (!value) return null;
  return {
    id: clauseId(),
    field: field as FilterField,
    operator: operator as FilterOperator,
    value,
  };
}

function toValue(raw: unknown): FilterValue | null {
  const tagged = asRecord(raw);
  if (!tagged) return null;
  switch (tagged.type) {
    case "text":
      return typeof tagged.value === "string" ? { type: "text", value: tagged.value } : null;
    case "number":
      return typeof tagged.value === "number" ? { type: "number", value: tagged.value } : null;
    case "float":
      return typeof tagged.value === "number" ? { type: "float", value: tagged.value } : null;
    case "bool":
      return typeof tagged.value === "boolean" ? { type: "bool", value: tagged.value } : null;
    case "text_list":
      return Array.isArray(tagged.value)
        ? {
            type: "text_list",
            value: tagged.value.filter((entry): entry is string => typeof entry === "string"),
          }
        : null;
    case "provider_score": {
      const record = asRecord(tagged.value);
      if (!record) return null;
      const provider = typeof record.provider === "string" ? record.provider : "";
      const metric = typeof record.metric === "string" ? record.metric : "";
      if (!provider || !metric) return null;
      return {
        type: "provider_score",
        value: {
          provider,
          metric,
          threshold: typeof record.threshold === "number" ? record.threshold : Number.NaN,
        },
      };
    }
    default:
      return null;
  }
}
