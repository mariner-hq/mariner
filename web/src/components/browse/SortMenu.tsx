import { ChevronDown, SortAsc } from "lucide-react";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/DropdownMenu";

export interface SortOption<T extends string> {
  value: T;
  label: string;
}

/** Sort dropdown for listing surfaces; the caller supplies the options. */
export function SortMenu<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  /** Accessible name for the menu trigger. */
  label: string;
  value: T;
  options: readonly SortOption<T>[];
  onChange: (value: T) => void;
}) {
  const active = options.find((option) => option.value === value);
  return (
    <DropdownMenu
      label={label}
      align="left"
      trigger={
        <span className="inline-flex items-center gap-2 rounded-lg border border-outline-variant bg-surface-container-high px-3 py-1.5 text-label-md text-on-surface transition-colors hover:bg-surface-container">
          <SortAsc className="h-4 w-4" aria-hidden="true" />
          {active?.label ?? value}
          <ChevronDown className="h-4 w-4" aria-hidden="true" />
        </span>
      }
    >
      {options.map((option) => (
        <DropdownMenuItem
          key={option.value}
          checked={option.value === value}
          onSelect={() => onChange(option.value)}
        >
          {option.label}
        </DropdownMenuItem>
      ))}
    </DropdownMenu>
  );
}
