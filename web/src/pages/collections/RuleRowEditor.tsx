import { Trash2 } from "lucide-react";
import { FIELD_INPUT_CLASSES } from "@/lib/constants";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import {
  NUMBER_FIELDS,
  OPERATORS_BY_FIELD,
  TYPE_OPTIONS,
  WATCHED_OPTIONS,
  type RuleField,
  type RuleRow,
} from "@/pages/collections/smart-playlist-rules";

export interface RuleRowEditorProps {
  rule: RuleRow;
  index: number;
  onUpdate: (patch: Partial<RuleRow>) => void;
  onRemove: () => void;
}

/** One smart-playlist rule row: field select, operator select, value input,
 *  and remove button. Changing the field resets the operator and value so a
 *  stale combination from another field can never ship in the payload. */
export function RuleRowEditor({ rule, index, onUpdate, onRemove }: RuleRowEditorProps) {
  function changeField(field: RuleField) {
    const operators = OPERATORS_BY_FIELD[field];
    const defaultValue = field === "watched" ? "yes" : field === "library_type" ? "movie" : "";
    onUpdate({ field, operator: operators[0] ?? "eq", value: defaultValue });
  }

  return (
    <div className="flex flex-wrap items-center gap-2">
      <select
        aria-label={strings.collections.ruleField(index + 1)}
        value={rule.field}
        onChange={(event) => changeField(event.target.value as RuleField)}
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
          onChange={(event) => onUpdate({ operator: event.target.value as RuleRow["operator"] })}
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
          onChange={(event) => onUpdate({ value: event.target.value })}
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
          onChange={(event) => onUpdate({ value: event.target.value })}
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
          onChange={(event) => onUpdate({ value: event.target.value })}
          placeholder={
            rule.field === "genre" ? strings.collections.genreValuePlaceholder : strings.collections.valuePlaceholder
          }
          className={cn(FIELD_INPUT_CLASSES, "min-w-40 flex-1")}
        />
      )}
      <button
        type="button"
        aria-label={strings.collections.removeRule(index + 1)}
        onClick={onRemove}
        className="rounded-md p-2 text-on-surface-variant transition-colors hover:text-error"
      >
        <Trash2 className="h-4 w-4" />
      </button>
    </div>
  );
}
