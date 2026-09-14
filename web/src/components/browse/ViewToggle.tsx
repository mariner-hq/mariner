import type { LucideIcon } from "lucide-react";
import { cn } from "@/lib/utils";

export interface ViewOption<T extends string> {
  value: T;
  /** Accessible name for the option button (icon-only control). */
  label: string;
  icon: LucideIcon;
}

/** Segmented view switcher; the selection is exposed via `aria-pressed`. */
export function ViewToggle<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  /** Accessible name for the button group. */
  label: string;
  value: T;
  options: readonly ViewOption<T>[];
  onChange: (value: T) => void;
}) {
  return (
    <div
      role="group"
      aria-label={label}
      className="flex h-9 items-center rounded-lg border border-outline-variant bg-surface-container-high p-1"
    >
      {options.map((option) => {
        const Icon = option.icon;
        const active = option.value === value;
        return (
          <button
            key={option.value}
            type="button"
            aria-label={option.label}
            aria-pressed={active}
            onClick={() => onChange(option.value)}
            className={cn(
              "flex h-7 w-7 items-center justify-center rounded-md transition-colors",
              active
                ? "bg-secondary-container text-accent-sea-glass"
                : "text-on-surface-variant hover:text-on-surface",
            )}
          >
            <Icon className="h-4 w-4" aria-hidden="true" />
          </button>
        );
      })}
    </div>
  );
}
