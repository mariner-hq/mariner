import { Trash2 } from "lucide-react";
import { Select } from "@/components/ui/Select";
import { PersonPicker } from "@/components/browse/PersonPicker";
import { ProviderScoreControl } from "@/components/browse/ProviderScoreControl";
import { useGenres } from "@/hooks/use-genres";
import { useLibraries } from "@/hooks/use-libraries";
import {
  CONTENT_RATINGS,
  FIELD_INPUT_CLASSES,
  LIBRARY_TYPE_LABELS,
  LIBRARY_TYPES,
} from "@/lib/constants";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import { DEFAULT_PROVIDER_SCORE, type FilterClause, type FilterValue } from "@/lib/browse-model";
import {
  changeClauseField,
  fieldSpec,
  RULE_FIELD_OPTIONS,
  type FilterControl,
} from "./smart-playlist-rules";

export interface RuleEditorProps {
  clause: FilterClause;
  index: number;
  onChange: (clause: FilterClause) => void;
  onRemove: () => void;
}

/** One smart-playlist clause: field select, operator select, and a typed value
 *  control. Changing the field resets the operator and value together so a
 *  stale combination from another field can never ship in the payload. */
export function RuleEditor({ clause, index, onChange, onRemove }: RuleEditorProps) {
  const spec = fieldSpec(clause.field);

  /** Changing the criterion keeps the value the user already typed — only a
   *  field change (which can change the value's type) resets it. */
  function setOperator(operator: FilterClause["operator"]) {
    onChange({ ...clause, operator });
  }

  function setValue(value: FilterValue) {
    onChange({ ...clause, value });
  }

  return (
    <div className="flex flex-wrap items-center gap-2">
      <Select
        aria-label={strings.collections.ruleField(index + 1)}
        value={clause.field}
        options={RULE_FIELD_OPTIONS}
        onChange={(event) => {
          const next = RULE_FIELD_OPTIONS.find((option) => option.value === event.target.value);
          if (next) onChange(changeClauseField(clause, next.value));
        }}
        className="min-w-36"
      />

      {spec.operators.length > 1 && (
        <Select
          aria-label={strings.collections.ruleOperator(index + 1)}
          value={clause.operator}
          options={spec.operators.map((operator) => ({
            value: operator,
            label: strings.collections.operatorLabels[operator],
          }))}
          onChange={(event) => {
            const operator = spec.operators.find((candidate) => candidate === event.target.value);
            if (operator) setOperator(operator);
          }}
        />
      )}

      <ValueControl
        clause={clause}
        index={index}
        control={spec.control}
        onChange={setValue}
      />

      <button
        type="button"
        aria-label={strings.collections.removeRule(index + 1)}
        onClick={onRemove}
        className="rounded-md p-2 text-on-surface-variant transition-colors hover:text-error"
      >
        <Trash2 className="h-4 w-4" aria-hidden="true" />
      </button>
    </div>
  );
}

function ValueControl({
  clause,
  index,
  control,
  onChange,
}: {
  clause: FilterClause;
  index: number;
  control: FilterControl;
  onChange: (value: FilterValue) => void;
}) {
  const { data: genres = [] } = useGenres();
  const { data: libraries = [] } = useLibraries();
  const label = strings.collections.ruleValue(index + 1);

  if (control === "bool") {
    const current = clause.value.type === "bool" ? clause.value.value : false;
    return (
      <div role="group" aria-label={label} className="flex gap-1.5">
        {[
          { value: true, text: strings.collections.watchedYes },
          { value: false, text: strings.collections.watchedNo },
        ].map((option) => (
          <button
            key={String(option.value)}
            type="button"
            aria-pressed={current === option.value}
            onClick={() => onChange({ type: "bool", value: option.value })}
            className={cn(
              "rounded-full border px-3 py-1 text-label-md transition-colors",
              current === option.value
                ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                : "border-outline-variant text-on-surface-variant hover:text-on-surface",
            )}
          >
            {option.text}
          </button>
        ))}
      </div>
    );
  }

  if (control === "person") {
    const values = clause.value.type === "text_list" ? clause.value.value : [];
    return (
      <PersonPicker
        selected={values}
        label={label}
        onChange={(ids) => onChange({ type: "text_list", value: ids })}
      />
    );
  }

  if (control === "provider_score") {
    const current =
      clause.value.type === "provider_score"
        ? clause.value.value
        : { ...DEFAULT_PROVIDER_SCORE, threshold: Number.NaN };
    return (
      <ProviderScoreControl
        value={{
          provider: current.provider,
          metric: current.metric,
          threshold: Number.isFinite(current.threshold) ? String(current.threshold) : "",
        }}
        operator={clause.operator === "lt" || clause.operator === "lte" ? clause.operator : "gte"}
        onChange={(next) =>
          onChange({
            type: "provider_score",
            value: {
              provider: next.provider,
              metric: next.metric,
              threshold: next.threshold === "" ? Number.NaN : Number(next.threshold),
            },
          })
        }
      />
    );
  }

  if (control === "list") {
    const values = clause.value.type === "text_list" ? clause.value.value : [];
    const options =
      clause.field === "kind"
        ? LIBRARY_TYPES.map((kind) => ({ value: kind, label: LIBRARY_TYPE_LABELS[kind] }))
        : clause.field === "genre"
          ? genres.map((genre) => ({ value: genre.id, label: genre.name }))
          : clause.field === "library"
            ? libraries.map((library) => ({ value: library.id, label: library.name }))
            : CONTENT_RATINGS.map((rating) => ({ value: rating, label: rating }));
    return (
      <div role="group" aria-label={label} className="flex flex-wrap gap-1.5">
        {options.map((option) => {
          const active = values.includes(option.value);
          return (
            <button
              key={option.value}
              type="button"
              aria-pressed={active}
              onClick={() =>
                onChange({
                  type: "text_list",
                  value: active
                    ? values.filter((value) => value !== option.value)
                    : [...values, option.value],
                })
              }
              className={cn(
                "rounded-full border px-2.5 py-1 text-label-md transition-colors",
                active
                  ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                  : "border-outline-variant text-on-surface-variant hover:text-on-surface",
              )}
            >
              {option.label}
            </button>
          );
        })}
      </div>
    );
  }

  const isNumeric = control === "number" || control === "float";
  const current =
    isNumeric && (clause.value.type === "number" || clause.value.type === "float")
      ? Number.isNaN(clause.value.value)
        ? ""
        : clause.value.value
      : clause.value.type === "text"
        ? clause.value.value
        : "";
  return (
    <input
      type={isNumeric ? "number" : "text"}
      step={control === "float" ? "0.5" : "1"}
      aria-label={label}
      value={current}
      onChange={(event) =>
        onChange(
          isNumeric
            ? {
                type: control === "float" ? "float" : "number",
                // An empty box is "no value yet", not `0` — the clause is
                // dropped until the user enters a number.
                value: event.target.value === "" ? Number.NaN : Number(event.target.value),
              }
            : { type: "text", value: event.target.value },
        )
      }
      placeholder={strings.collections.valuePlaceholder}
      className={cn(FIELD_INPUT_CLASSES, "min-w-32 flex-1")}
    />
  );
}
