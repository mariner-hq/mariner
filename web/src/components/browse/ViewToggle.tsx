import type { LucideIcon } from "lucide-react";
import { cn } from "@/lib/utils";

export interface ViewOption<T extends string> {
  value: T;
  /** Accessible name for the icon-only button. */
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
  label: string;
  value: T;
  options: readonly ViewOption<T>[];
  onChange: (value: T) => void;
}) {
  return (
    <div
      role="group"
      aria-label={label}
      className="flex min-h-11 items-center gap-1 rounded-xl border chrome-border bg-surface-container/85 p-1"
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
              "flex h-8 w-11 items-center justify-center rounded-lg transition-colors",
              active
                ? "bg-accent-sea-glass/15 text-accent-sea-glass"
                : "text-on-surface-variant hover:text-on-surface",
            )}
          >
            <Icon className="size-5" aria-hidden="true" />
          </button>
        );
      })}
    </div>
  );
}
