import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Plus, Sparkles, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { FIELD_INPUT_CLASSES } from "@/lib/constants";
import { useCreateSmartPlaylist, type SmartPlaylistRulePayload } from "@/hooks/use-smart-playlists";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

type RuleField = SmartPlaylistRulePayload["field"];
type RuleOperator = "in" | "not_in" | "eq" | "gt" | "gte" | "lt" | "lte" | "not_eq";

interface RuleRow {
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
function makeRule(): RuleRow {
  nextRuleId += 1;
  return { id: `rule-${RULE_ID_SEED}-${nextRuleId}`, field: "genre", operator: "in", value: "" };
}

/** The operators each field accepts — the backend rejects anything else
 *  (unknown `field`/`operator` is a 422), so only valid combos are offered. */
const OPERATORS_BY_FIELD: Record<RuleField, RuleOperator[]> = {
  genre: ["in", "not_in"],
  year: ["eq", "gt", "gte", "lt", "lte"],
  rating: ["eq", "gt", "gte", "lt", "lte"],
  added_within_days: [],
  watched: [],
  library_type: ["eq", "not_eq"],
  title: [],
};

/** Numeric fields get a number input; everything else is text or a select. */
const NUMBER_FIELDS: RuleField[] = ["year", "rating", "added_within_days"];

const WATCHED_OPTIONS = [
  { value: "yes", label: strings.collections.watchedYes },
  { value: "no", label: strings.collections.watchedNo },
] as const;

const TYPE_OPTIONS = [
  { value: "movie", label: strings.collections.typeMovie },
  { value: "tv", label: strings.collections.typeTv },
  { value: "music", label: strings.collections.typeMusic },
  { value: "other", label: strings.collections.typeOther },
] as const;

const SORT_OPTIONS = [
  "added_desc",
  "added_asc",
  "rating_desc",
  "rating_asc",
  "year_desc",
  "year_asc",
  "title_asc",
] as const;

function buildRule(rule: RuleRow): SmartPlaylistRulePayload {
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

/** Smart playlist builder — name + AND-combined rule rows (08, P8.4). The
 *  backend combines clauses with implicit AND, so there is no OR builder. */
export function SmartPlaylistBuilderPage() {
  const navigate = useNavigate();
  const createPlaylist = useCreateSmartPlaylist();
  const [name, setName] = useState("");
  const [sortOrder, setSortOrder] = useState<string>("added_desc");
  const [rules, setRules] = useState<RuleRow[]>([makeRule()]);

  function updateRule(index: number, patch: Partial<RuleRow>) {
    setRules((current) => current.map((rule, i) => (i === index ? { ...rule, ...patch } : rule)));
  }

  function changeField(index: number, field: RuleField) {
    // Reset operator + value on field change: a stale operator from another
    // field (or an empty number input) must never ship in the payload.
    const operators = OPERATORS_BY_FIELD[field];
    const defaultValue = field === "watched" ? "yes" : field === "library_type" ? "movie" : "";
    setRules((current) =>
      current.map((rule, i) =>
        i === index ? { ...rule, field, operator: operators[0] ?? "eq", value: defaultValue } : rule,
      ),
    );
  }

  const invalid = name.trim().length === 0 || rules.some((rule) => rule.value.trim().length === 0);

  async function save() {
    if (invalid || createPlaylist.isPending) return;
    try {
      const created = await createPlaylist.mutateAsync({
        name: name.trim(),
        sort_order: sortOrder,
        rules: rules.map(buildRule),
      });
      void navigate({ to: "/smart-playlists/$id", params: { id: created.id } });
    } catch {
      // createPlaylist.isError renders the inline note below.
    }
  }

  return (
    <div className="mx-auto max-w-2xl py-4">
      <div className="mb-8 border-b border-outline-variant/30 pb-4">
        <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.collections.newPlaylistTitle}</h1>
      </div>

      <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
        <label htmlFor="playlist-name" className="block text-headline-md font-headline-md text-on-surface">
          {strings.collections.nameLabel}
        </label>
        <input
          id="playlist-name"
          type="text"
          value={name}
          onChange={(event) => setName(event.target.value)}
          placeholder={strings.collections.namePlaceholder}
          className={cn(FIELD_INPUT_CLASSES, "mt-2 w-full")}
        />

        <div className="mt-6 flex flex-wrap items-center justify-between gap-3">
          <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
            <Sparkles className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
            {strings.collections.allRulesAnd}
          </h2>
          <label className="flex items-center gap-2 text-sm text-on-surface-variant">
            {strings.collections.sortBy}
            <select value={sortOrder} onChange={(event) => setSortOrder(event.target.value)} className={FIELD_INPUT_CLASSES}>
              {SORT_OPTIONS.map((value) => (
                <option key={value} value={value}>
                  {strings.collections.sortOptions[value]}
                </option>
              ))}
            </select>
          </label>
        </div>

        <div className="mt-4 space-y-3">
          {rules.map((rule, index) => (
            <div key={rule.id} className="flex flex-wrap items-center gap-2">
              <select
                aria-label={strings.collections.ruleField(index + 1)}
                value={rule.field}
                onChange={(event) => changeField(index, event.target.value as RuleField)}
                className={FIELD_INPUT_CLASSES}
              >
                {Object.entries(strings.collections.ruleFieldLabels).map(([value, label]) => (
                  <option key={value} value={value}>
                    {label}
                  </option>
                ))}
              </select>
              {OPERATORS_BY_FIELD[rule.field].length > 0 && (
                <select
                  aria-label={strings.collections.ruleOperator(index + 1)}
                  value={rule.operator}
                  onChange={(event) => updateRule(index, { operator: event.target.value as RuleOperator })}
                  className={FIELD_INPUT_CLASSES}
                >
                  {OPERATORS_BY_FIELD[rule.field].map((operator) => (
                    <option key={operator} value={operator}>
                      {strings.collections.operatorLabels[operator]}
                    </option>
                  ))}
                </select>
              )}
              {rule.field === "watched" ? (
                <select
                  aria-label={strings.collections.ruleValue(index + 1)}
                  value={rule.value}
                  onChange={(event) => updateRule(index, { value: event.target.value })}
                  className={FIELD_INPUT_CLASSES}
                >
                  {WATCHED_OPTIONS.map((option) => (
                    <option key={option.value} value={option.value}>
                      {option.label}
                    </option>
                  ))}
                </select>
              ) : rule.field === "library_type" ? (
                <select
                  aria-label={strings.collections.ruleValue(index + 1)}
                  value={rule.value}
                  onChange={(event) => updateRule(index, { value: event.target.value })}
                  className={FIELD_INPUT_CLASSES}
                >
                  {TYPE_OPTIONS.map((option) => (
                    <option key={option.value} value={option.value}>
                      {option.label}
                    </option>
                  ))}
                </select>
              ) : (
                <input
                  type={NUMBER_FIELDS.includes(rule.field) ? "number" : "text"}
                  aria-label={strings.collections.ruleValue(index + 1)}
                  value={rule.value}
                  onChange={(event) => updateRule(index, { value: event.target.value })}
                  placeholder={
                    rule.field === "genre" ? strings.collections.genreValuePlaceholder : strings.collections.valuePlaceholder
                  }
                  className={cn(FIELD_INPUT_CLASSES, "min-w-40 flex-1")}
                />
              )}
              <button
                type="button"
                aria-label={strings.collections.removeRule(index + 1)}
                onClick={() => setRules((current) => current.filter((item) => item.id !== rule.id))}
                className="rounded-md p-2 text-on-surface-variant transition-colors hover:text-error"
              >
                <Trash2 className="h-4 w-4" />
              </button>
            </div>
          ))}
        </div>

        <button
          type="button"
          onClick={() => setRules((current) => [...current, makeRule()])}
          className="mt-4 flex items-center gap-2 text-sm text-accent-sea-glass transition-colors hover:text-accent-sea-glass/80"
        >
          <Plus className="h-4 w-4" aria-hidden="true" />
          {strings.collections.addRule}
        </button>
      </section>

      {createPlaylist.isError && (
        <p role="alert" className="mt-4 text-label-md text-error">
          {strings.collections.saveFailed}
        </p>
      )}

      <div className="mt-6 flex justify-end gap-3">
        <Button variant="ghost" onClick={() => void navigate({ to: "/collections" })}>
          {strings.collections.back}
        </Button>
        <Button variant="accent" onClick={() => void save()} disabled={invalid || createPlaylist.isPending}>
          {strings.collections.savePlaylist}
        </Button>
      </div>
    </div>
  );
}
