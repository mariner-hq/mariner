import { ArrowDown, ArrowUp, ChevronDown, Plus, SortAsc, X } from "lucide-react";
import { Popover } from "@/components/ui/Popover";
import { Select } from "@/components/ui/Select";
import { TOOLBAR_CONTROL_CLASSES } from "@/components/browse/browse-options";
import type { SortFieldOption } from "@/lib/browse-model";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** A parsed sort key; the field vocabulary belongs to the caller. */
interface SortKey {
  field: string;
  direction: "asc" | "desc";
}

function flip(direction: "asc" | "desc"): "asc" | "desc" {
  return direction === "asc" ? "desc" : "asc";
}

function parseKeys(value: string, isField: (field: string) => boolean): SortKey[] {
  return value.split(",").flatMap((token) => {
    const trimmed = token.trim();
    const separator = trimmed.lastIndexOf("_");
    if (separator <= 0) return [];
    const field = trimmed.slice(0, separator);
    const direction = trimmed.slice(separator + 1);
    if (!isField(field) || (direction !== "asc" && direction !== "desc")) return [];
    return [{ field, direction }];
  });
}

function serialize(keys: SortKey[]): string {
  return keys.map((key) => `${key.field}_${key.direction}`).join(",");
}

interface SortMenuProps {
  align?: "left" | "right";
  /** Serialized sort list (URL form). */
  value: string;
  onChange: (next: string) => void;
  fields: readonly SortFieldOption[];
  isField: (field: string) => boolean;
  fieldLabel: (field: string) => string;
  fieldHint?: (field: string) => string | undefined;
  defaultField: string;
  tiebreakerField: string;
  label: string;
}

/**
 * Multi-key sort editor — primary key first, then ordered tiebreakers; the field
 * vocabulary and labels come from the caller. A positional list, so index keys
 * are the row identity.
 */
export function SortMenu({
  align = "right",
  value,
  onChange,
  fields,
  isField,
  fieldLabel,
  fieldHint,
  defaultField,
  tiebreakerField,
  label,
}: SortMenuProps) {
  const parsed = parseKeys(value, isField);
  const active: SortKey[] = parsed.length > 0 ? parsed : [{ field: defaultField, direction: "asc" }];

  function commit(next: SortKey[]) {
    onChange(serialize(next));
  }

  function setField(index: number, raw: string) {
    if (!isField(raw)) return;
    commit(active.map((key, i) => (i === index ? { ...key, field: raw } : key)));
  }

  function setDirection(index: number) {
    commit(active.map((key, i) => (i === index ? { ...key, direction: flip(key.direction) } : key)));
  }

  function removeLevel(index: number) {
    commit(active.filter((_, i) => i !== index));
  }

  function addLevel() {
    commit([...active, { field: tiebreakerField, direction: "desc" }]);
  }

  const primary = active[0];

  return (
    <Popover
      label={label}
      align={align}
      trigger={
        <span className={TOOLBAR_CONTROL_CLASSES}>
          <SortAsc className="h-4 w-4" aria-hidden="true" />
          {fieldLabel(primary.field)}
          {primary.direction === "asc" ? (
            <ArrowUp className="h-3.5 w-3.5" aria-hidden="true" />
          ) : (
            <ArrowDown className="h-3.5 w-3.5" aria-hidden="true" />
          )}
          <ChevronDown className="h-4 w-4" aria-hidden="true" />
        </span>
      }
      contentClassName="w-80 p-3"
    >
      <div className="space-y-3">
        {active.map((key, index) => {
          const hint = fieldHint?.(key.field);
          return (
            <div key={key.field}>
              <div className="flex items-center gap-2">
                <label className="sr-only" htmlFor={`sort-field-${index}`}>
                  {index === 0 ? strings.browse.sortPrimary : strings.browse.sortThenBy}
                </label>
                <Select
                  id={`sort-field-${index}`}
                  value={key.field}
                  options={fields}
                  onChange={(event) => setField(index, event.target.value)}
                  className="flex-1"
                />
                <button
                  type="button"
                  aria-label={key.direction === "asc" ? strings.browse.sortAscending : strings.browse.sortDescending}
                  onClick={() => setDirection(index)}
                  className="rounded-md border border-outline-variant p-2 text-on-surface-variant transition-colors hover:text-on-surface"
                >
                  {key.direction === "asc" ? (
                    <ArrowUp className="h-4 w-4" aria-hidden="true" />
                  ) : (
                    <ArrowDown className="h-4 w-4" aria-hidden="true" />
                  )}
                </button>
                {active.length > 1 && (
                  <button
                    type="button"
                    aria-label={strings.browse.removeSort}
                    onClick={() => removeLevel(index)}
                    className="rounded-md p-2 text-on-surface-variant transition-colors hover:text-error"
                  >
                    <X className="h-4 w-4" aria-hidden="true" />
                  </button>
                )}
              </div>
              {hint && <p className="mt-1 ps-1 text-xs text-on-surface-variant">{hint}</p>}
            </div>
          );
        })}
        <button
          type="button"
          onClick={addLevel}
          className={cn(
            "inline-flex items-center gap-1.5 text-label-md text-on-surface-variant transition-colors hover:text-on-surface",
          )}
        >
          <Plus className="h-3.5 w-3.5" aria-hidden="true" />
          {strings.browse.addTiebreaker}
        </button>
      </div>
    </Popover>
  );
}
