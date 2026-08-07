import { useMemo, type SelectHTMLAttributes } from "react";
import { cn } from "@/lib/utils";

export interface SelectOption {
  value: string;
  label: string;
}

export interface SelectProps extends Omit<SelectHTMLAttributes<HTMLSelectElement>, "children"> {
  options: readonly SelectOption[] | readonly string[];
  placeholder?: string;
}

/** Dark select field — grants, schedules, quality (design-system.md §9). */
export function Select({ options, placeholder, className, ...props }: SelectProps) {
  const normalized: SelectOption[] = useMemo(
    () => options.map((option) => (typeof option === "string" ? { value: option, label: option } : option)),
    [options],
  );
  return (
    <select
      className={cn(
        "rounded-md border border-outline-variant bg-surface-container px-3 py-2 text-sm text-on-surface focus:border-accent-sea-glass focus:outline-none",
        className,
      )}
      {...props}
    >
      {placeholder && <option value="">{placeholder}</option>}
      {normalized.map((option) => (
        <option key={option.value} value={option.value}>
          {option.label}
        </option>
      ))}
    </select>
  );
}
