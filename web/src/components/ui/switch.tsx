import { cn } from "@/lib/utils";

export interface SwitchProps {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  /** Accessible name — required so the switch is never an anonymous control. */
  label: string;
  disabled?: boolean;
  className?: string;
}

/** Toggle — grants, autoplay, schedules, permissions (§9). */
export function Switch({ checked, onCheckedChange, label, disabled, className }: SwitchProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onCheckedChange(!checked)}
      className={cn(
        "relative inline-flex h-6 w-11 shrink-0 items-center rounded-full border transition-colors",
        checked ? "border-accent-sea-glass bg-accent-sea-glass" : "border-outline-variant bg-surface-container-high",
        disabled && "opacity-50",
        className,
      )}
    >
      <span
        className={cn(
          "inline-block h-4 w-4 transform rounded-full transition-transform",
          checked ? "translate-x-6 bg-on-primary" : "translate-x-1 bg-on-surface-variant",
        )}
      />
    </button>
  );
}
