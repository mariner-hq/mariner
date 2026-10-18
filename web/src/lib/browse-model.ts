/**
 * Browse query model — the frontend's mirror of the compound query vocabulary
 * (`crates/db/src/models/browse_query/`). Sort keys serialize to the same
 * `field_direction` tokens the API parses; filters compile to a single AND
 * group of clauses, which is what live browsing needs (nested OR is reserved
 * for smart playlists).
 *
 * Filter state lives in the URL as one readable param per clause
 * (`year_gte=2010`), so a filtered listing is shareable and hand-editable.
 */

import { LIBRARY_TYPE_LABELS } from "@/lib/constants";
import { strings } from "@/lib/strings";

/** Sortable fields — the API's `SortField` snake_case names. */
export const SORT_FIELDS = [
  "title",
  "added",
  "updated",
  "year",
  "release_date",
  "rating",
  "popularity",
  "mariner_score",
  "runtime",
  "size",
  "episode_count",
  "season_count",
  "next_air_date",
] as const;
export type SortField = (typeof SORT_FIELDS)[number];

export type SortDirection = "asc" | "desc";

export interface SortKey {
  field: SortField;
  direction: SortDirection;
}

/** One selectable sort field for the sort menu (any surface's vocabulary). */
export interface SortFieldOption {
  value: string;
  label: string;
}

const SORT_FIELD_LABELS: Record<SortField, string> = {
  title: strings.library.title,
  added: strings.browse.sortAdded,
  updated: strings.browse.sortUpdated,
  year: strings.library.year,
  release_date: strings.browse.sortReleaseDate,
  rating: strings.browse.sortRating,
  popularity: strings.browse.sortPopularity,
  mariner_score: strings.browse.sortMarinerScore,
  runtime: strings.browse.sortRuntime,
  size: strings.browse.sortSize,
  episode_count: strings.browse.sortEpisodes,
  season_count: strings.browse.sortSeasons,
  next_air_date: strings.browse.sortNextAir,
};

export function sortFieldLabel(field: SortField): string {
  return SORT_FIELD_LABELS[field];
}

/** One-line help for the sort fields whose meaning is not self-evident. */
const SORT_FIELD_HINTS: Partial<Record<SortField, string>> = {
  rating: strings.browse.sortRatingHint,
  popularity: strings.browse.sortPopularityHint,
  mariner_score: strings.browse.sortMarinerScoreHint,
};

export function sortFieldHint(field: string): string | undefined {
  return SORT_FIELD_HINTS[field as SortField];
}

export const SORT_FIELD_OPTIONS = SORT_FIELDS.map((field) => ({
  value: field,
  label: SORT_FIELD_LABELS[field],
}));

export function isSortField(value: string): value is SortField {
  return (SORT_FIELDS as readonly string[]).includes(value);
}

/** The serialized token for one sort key (`rating_desc`). */
export function sortToken(key: SortKey): string {
  return `${key.field}_${key.direction}`;
}

/** Parse one serialized sort token; `null` for anything unknown. */
export function parseSortToken(token: string): SortKey | null {
  const separator = token.lastIndexOf("_");
  if (separator <= 0) return null;
  const field = token.slice(0, separator);
  const direction = token.slice(separator + 1);
  if (!isSortField(field)) return null;
  if (direction !== "asc" && direction !== "desc") return null;
  return { field, direction };
}

/** Parse a comma-separated sort list (the URL form). */
export function parseSortList(value: string): SortKey[] {
  return value
    .split(",")
    .map((token) => parseSortToken(token.trim()))
    .filter((key): key is SortKey => key !== null);
}

/** Serialize an ordered sort list to the URL form. */
export function serializeSortList(keys: SortKey[]): string {
  return keys.map(sortToken).join(",");
}

/** The default sort for a surface; `added_desc` keeps "recently added" first. */
export const DEFAULT_SORT: SortKey[] = [{ field: "title", direction: "asc" }];
export const RECENT_SORT: SortKey[] = [{ field: "added", direction: "desc" }];

// ── Filters ────────────────────────────────────────────────────────────────

/** Filterable fields — the API's `FilterField` snake_case names. */
export const FILTER_FIELDS = [
  "title",
  "kind",
  "genre",
  "year",
  "rating",
  "mariner_score",
  "runtime",
  "release_date",
  "added_within_days",
  "content_rating",
  "library",
  "person",
  "watched",
  "company",
  "network",
  "original_language",
  "country",
  "provider_score",
] as const;
export type FilterField = (typeof FILTER_FIELDS)[number];

export type FilterOperator =
  | "eq"
  | "not_eq"
  | "gt"
  | "gte"
  | "lt"
  | "lte"
  | "in"
  | "not_in"
  | "contains";

export type FilterValue =
  | { type: "text"; value: string }
  | { type: "number"; value: number }
  | { type: "float"; value: number }
  | { type: "bool"; value: boolean }
  | { type: "text_list"; value: string[] }
  | {
      type: "provider_score";
      value: { provider: string; metric: string; threshold: number };
    };

/**
 * Filter params — the URL *is* the filter state, as one plain param per
 * clause: `?genre_in=<id>,<id>&year_gte=2010&watched_eq=false`.
 *
 * The param name is `field_operator` and the value is the payload, so every
 * clause is individually readable, shareable, and hand-editable — no JSON
 * blob, no ids, no labels. `validateSearch` is the trust boundary: a param
 * that does not encode a valid clause is dropped, never trusted.
 */
export type FilterParams = Readonly<Record<string, string>>;

/** The param name for one field+operator clause (`rating_gte`). */
export function paramKey(field: FilterField, operator: FilterOperator): string {
  return `${field}_${operator}`;
}

/**
 * The operators each field accepts — the frontend mirror of the core
 * compiler's `validate_clause`. A pair
 * outside this matrix is dropped, never sent: the API would reject it with a
 * 422 the user cannot act on.
 */
const FILTER_OPERATORS: Record<FilterField, readonly FilterOperator[]> = {
  title: ["contains"],
  kind: ["in", "not_in"],
  genre: ["in", "not_in"],
  year: ["gt", "gte", "lt", "lte"],
  rating: ["gt", "gte", "lt", "lte"],
  mariner_score: ["gt", "gte", "lt", "lte"],
  runtime: ["gt", "gte", "lt", "lte"],
  release_date: ["gt", "gte", "lt", "lte"],
  added_within_days: ["eq"],
  content_rating: ["eq", "not_eq", "in", "not_in"],
  library: ["eq", "not_eq", "in", "not_in"],
  person: ["in", "not_in"],
  watched: ["eq"],
  company: ["contains"],
  network: ["contains"],
  original_language: ["eq", "not_eq", "in", "not_in"],
  country: ["eq", "not_eq", "in", "not_in"],
  provider_score: ["gt", "gte", "lt", "lte"],
};

/** Whether `field` may be filtered with `operator`. */
export function supportsOperator(field: FilterField, operator: FilterOperator): boolean {
  return FILTER_OPERATORS[field].includes(operator);
}

/**
 * One active filter. `id` is a unique *instance* identity for React keys and
 * chip removal — it is never part of the URL, which stores only
 * `field`/`operator`/`value` under a `field_operator` param.
 */
export interface FilterClause {
  id: string;
  field: FilterField;
  operator: FilterOperator;
  value: FilterValue;
}

let clauseSeed = 0;

/** A fresh unique clause identity (the smart-playlist draft's rule keys). */
export function clauseId(): string {
  clauseSeed += 1;
  return `clause-${clauseSeed}-${Math.random().toString(36).slice(2, 6)}`;
}

/** The clause params inside a validated search object. */
export function filterParams(search: Record<string, unknown>): FilterParams {
  const params: Record<string, string> = {};
  for (const [key, raw] of Object.entries(search)) {
    if (typeof raw !== "string") continue;
    if (parseParam(key, raw) !== null) params[key] = raw;
  }
  return params;
}

/** The clauses a param map encodes, in URL order, with positional ids. */
export function filterClauses(params: FilterParams): FilterClause[] {
  const clauses: FilterClause[] = [];
  for (const [key, raw] of Object.entries(params)) {
    const parsed = parseParam(key, raw);
    if (parsed === null) continue;
    clauses.push({ ...parsed, id: `param-${key}` });
  }
  return clauses;
}

/** The clause one `field_operator` param encodes; `null` when invalid. */
function parseParam(key: string, raw: string): Omit<FilterClause, "id"> | null {
  // The key is `field_operator`. Operators may contain `_` (`not_in`), so the
  // split tries every field and then every operator that field accepts —
  // longest key first, so `year_gte` cannot be read as field `year_g`.
  for (const field of FILTER_FIELDS) {
    if (!key.startsWith(`${field}_`)) continue;
    const operator = key.slice(field.length + 1);
    if (!supportsOperator(field, operator as FilterOperator)) return null;
    const value = parseValue(field, operator as FilterOperator, raw);
    if (value === null) return null;
    return { field, operator: operator as FilterOperator, value };
  }
  return null;
}

/** The default provider/metric pair a new per-provider clause starts from. */
export const DEFAULT_PROVIDER_SCORE = { provider: "tmdb", metric: "user_rating" } as const;

/** The metric tokens the API's `ScoreMetric` accepts (validated at decode). */
const SCORE_METRICS = ["user_rating", "critic_rating", "popularity"] as const;

/** Decode one param payload; `null` when it cannot be a value for the field. */
function parseValue(field: FilterField, operator: FilterOperator, raw: string): FilterValue | null {
  if (field === "provider_score") {
    // Encoded as `provider:metric:threshold` (e.g. `rt:critic_rating:80`).
    const [provider, metric, rawThreshold] = raw.split(":");
    const threshold = Number(rawThreshold);
    if (!provider || !SCORE_METRICS.includes(metric as (typeof SCORE_METRICS)[number])) {
      return null;
    }
    if (!Number.isFinite(threshold) || threshold < 0 || threshold > 100) return null;
    return { type: "provider_score", value: { provider, metric, threshold } };
  }
  if (operator === "in" || operator === "not_in") {
    const values = raw
      .split(",")
      .map((entry) => entry.trim())
      .filter((entry) => entry.length > 0);
    return values.length === 0 ? null : { type: "text_list", value: values };
  }
  if (field === "watched") {
    // The one boolean: stored as `true` / `false`, never as free text.
    if (raw !== "true" && raw !== "false") return null;
    return { type: "bool", value: raw === "true" };
  }
  if (operator === "contains" || operator === "eq" || operator === "not_eq") {
    const text = raw.trim();
    return text.length === 0 ? null : { type: "text", value: text };
  }
  // Comparison operators: whole numbers everywhere but a rating, which is a
  // 0-10 score and keeps its fraction.
  const amount = Number(raw);
  if (!Number.isFinite(amount)) return null;
  if (field === "rating") return { type: "float", value: amount };
  if (field === "mariner_score") {
    // The engine bounds this axis at 0–100 and rejects anything else.
    return amount >= 0 && amount <= 100 ? { type: "float", value: amount } : null;
  }
  return Number.isInteger(amount) ? { type: "number", value: amount } : null;
}

/**
 * Compile the params into the API's `FilterNode` — a single AND group over
 * flat clauses. Returns `undefined` for no params so the request simply omits
 * `filter`.
 */
export function toFilterNode(params: FilterParams): unknown {
  const clauses = filterClauses(params);
  if (clauses.length === 0) return undefined;
  return {
    kind: "group",
    conjunction: "and",
    children: clauses.map((clause) => ({
      kind: "clause",
      field: clause.field,
      operator: clause.operator,
      value: clause.value,
    })),
  };
}

// ── Param setters (the filter controls' write path) ────────────────────────

function withParam(params: FilterParams, key: string, raw: string | null): FilterParams {
  const next: Record<string, string> = { ...params };
  if (raw === null) delete next[key];
  else next[key] = raw;
  return next;
}

/** Set (blank clears) a multi-select clause. */
export function setListParam(
  params: FilterParams,
  field: FilterField,
  values: string[],
  operator: "in" | "not_in" = "in",
): FilterParams {
  return withParam(
    params,
    paramKey(field, operator),
    values.length === 0 ? null : values.join(","),
  );
}

/**
 * Set (blank or non-numeric clears) a numeric bound. A whole-number field
 * refuses a fraction rather than writing a param its own parser would drop, so
 * the input and the state can never disagree.
 */
export function setNumberParam(
  params: FilterParams,
  field: FilterField,
  operator: "gt" | "gte" | "lt" | "lte",
  raw: string,
): FilterParams {
  const trimmed = raw.trim();
  const amount = Number(trimmed);
  if (trimmed.length === 0 || !Number.isFinite(amount)) {
    return withParam(params, paramKey(field, operator), null);
  }
  // The Mariner score axis is 0–100; clamp so the URL never carries a value the
  // API rejects with a 422.
  if (field === "mariner_score") {
    const clamped = Math.min(100, Math.max(0, amount));
    return withParam(params, paramKey(field, operator), String(clamped));
  }
  const valid = field === "rating" || Number.isInteger(amount);
  return withParam(params, paramKey(field, operator), valid ? trimmed : null);
}

/** Set (blank clears) a text clause. */
export function setTextParam(
  params: FilterParams,
  field: FilterField,
  operator: "eq" | "not_eq" | "contains",
  raw: string,
): FilterParams {
  const text = raw.trim();
  return withParam(params, paramKey(field, operator), text.length === 0 ? null : text);
}

/** Set (blank/invalid clears) a per-provider score bound. Encoded in the URL
 *  as `provider:metric:threshold`. */
export function setProviderScoreParam(
  params: FilterParams,
  operator: "gt" | "gte" | "lt" | "lte",
  provider: string,
  metric: string,
  threshold: string,
): FilterParams {
  const trimmed = threshold.trim();
  const amount = Number(trimmed);
  if (
    provider.trim().length === 0 ||
    metric.trim().length === 0 ||
    trimmed.length === 0 ||
    !Number.isFinite(amount)
  ) {
    return withParam(params, paramKey("provider_score", operator), null);
  }
  // Clamp to the normalized 0–100 axis the API validates.
  const clamped = Math.min(100, Math.max(0, amount));
  return withParam(
    params,
    paramKey("provider_score", operator),
    `${provider.trim()}:${metric.trim()}:${clamped}`,
  );
}

/** Drop one clause param (a chip's `×`). */
export function withoutParam(params: FilterParams, key: string): FilterParams {
  return withParam(params, key, null);
}

// ── Presentation ───────────────────────────────────────────────────────────

/** Data a chip label may need from outside the model — genre names live in the
 *  genre list, not in the URL, so the caller supplies the lookup. */
export interface FilterLookups {
  genreName?: (id: string) => string | undefined;
  libraryName?: (id: string) => string | undefined;
  personName?: (id: string) => string | undefined;
}

function scalarText(value: FilterValue): string {
  switch (value.type) {
    case "text":
      return value.value;
    case "text_list":
      return value.value.join(", ");
    case "number":
    case "float":
    case "bool":
      return String(value.value);
    case "provider_score":
      return `${value.value.provider} ${value.value.metric} ${value.value.threshold}`;
  }
}

function numberValue(value: FilterValue): number | null {
  return value.type === "number" || value.type === "float" ? value.value : null;
}

function fieldLabel(field: FilterField): string {
  switch (field) {
    case "title":
      return strings.browse.filterTitle;
    case "kind":
      return strings.browse.filterType;
    case "genre":
      return strings.browse.filterGenre;
    case "year":
      return strings.browse.filterYear;
    case "rating":
      return strings.browse.filterRating;
    case "mariner_score":
      return strings.browse.filterMarinerScore;
    case "content_rating":
      return strings.browse.filterContentRating;
    case "company":
      return strings.browse.filterCompany;
    case "network":
      return strings.browse.filterNetwork;
    case "original_language":
      return strings.browse.filterLanguage;
    case "country":
      return strings.browse.filterCountry;
    case "library":
      return strings.browse.filterLibrary;
    case "person":
      return strings.browse.filterPerson;
    case "provider_score":
      return strings.browse.filterProviderScore;
    default:
      return field;
  }
}

/**
 * The chip text for one clause. Derived, never stored: a renamed genre must
 * not leave a stale label behind in the URL or in component state.
 */
export function clauseLabel(clause: FilterClause, lookups: FilterLookups = {}): string {
  const { field, operator, value } = clause;
  const listed = value.type === "text_list" ? value.value : [];
  switch (field) {
    case "kind":
      return strings.browse.filterTypeChip(listed.map(kindLabel).join(", "));
    case "genre":
      return strings.browse.filterGenreChip(
        listed.map((id) => lookups.genreName?.(id) ?? id).join(", "),
      );
    case "content_rating":
      return strings.browse.filterRatingChip(listed.join(", "));
    case "title":
      return strings.browse.filterTitleChip(scalarText(value));
    case "company":
      return strings.browse.filterStudioChip(scalarText(value));
    case "network":
      return strings.browse.filterNetworkChip(scalarText(value));
    case "original_language":
      return strings.browse.filterLanguageChip(scalarText(value));
    case "country":
      return strings.browse.filterCountryChip(scalarText(value));
    case "library":
      return strings.browse.filterLibraryChip(
        listed.map((id) => lookups.libraryName?.(id) ?? id).join(", "),
      );
    case "person":
      return strings.browse.filterPersonChip(
        listed.map((id) => lookups.personName?.(id) ?? id).join(", "),
      );
    case "provider_score": {
      if (value.type !== "provider_score") break;
      const { provider, metric, threshold } = value.value;
      const symbol =
        operator === "gt" ? ">" : operator === "gte" ? "≥" : operator === "lt" ? "<" : "≤";
      return strings.browse.filterProviderScoreChip(`${provider} ${metric} ${symbol} ${threshold}`);
    }
    default:
      break;
  }
  const amount = numberValue(value);
  if (amount !== null) {
    if (field === "year" && operator === "gte") return strings.browse.filterYearFrom(amount);
    if (field === "year" && operator === "lte") return strings.browse.filterYearTo(amount);
    if (field === "rating" && operator === "gte") return strings.browse.filterRatingMin(amount);
    if (field === "rating" && operator === "lte") return strings.browse.filterRatingMax(amount);
  }
  return strings.browse.filterGenericChip(fieldLabel(field), scalarText(value));
}

/** Library-type tokens are stored, labels are not — map one to the other. */
function kindLabel(raw: string): string {
  const labels: Record<string, string | undefined> = LIBRARY_TYPE_LABELS;
  return labels[raw] ?? raw;
}
