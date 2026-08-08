import { cn, cssVars } from "@/lib/utils";

export interface ProgressProps {
  /** 0–100. Ignored while `indeterminate`. */
  value: number;
  variant?: "accent" | "neutral" | "destructive";
  /** True when the total is unknown (e.g. the scan file-walk phase) — an
   *  animated sweep instead of a measured fill. */
  indeterminate?: boolean;
  className?: string;
}

/** Progress / seek bar — buffered segments, storage, watched (§9). */
export function Progress({ value, variant = "accent", indeterminate = false, className }: ProgressProps) {
  const clamped = Math.min(100, Math.max(0, value));
  return (
    <div
      role="progressbar"
      aria-valuenow={indeterminate ? undefined : clamped}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-busy={indeterminate || undefined}
      className={cn("h-1 w-full overflow-hidden rounded-full bg-surface-container-highest", className)}
    >
      <div
        className={cn(
          "w-fill h-full rounded-full transition-width duration-200",
          variant === "accent" && "bg-accent-sea-glass",
          variant === "neutral" && "bg-on-surface-variant",
          variant === "destructive" && "bg-error",
          indeterminate && "progress-indeterminate",
        )}
        style={cssVars({ "--fill": indeterminate ? "40%" : `${clamped}%` })}
      />
    </div>
  );
}
