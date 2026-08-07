import { cn, cssVars } from "@/lib/utils";

export interface ProgressProps {
  /** 0–100. */
  value: number;
  variant?: "accent" | "neutral" | "destructive";
  className?: string;
}

/** Progress / seek bar — buffered segments, storage, watched (§9). */
export function Progress({ value, variant = "accent", className }: ProgressProps) {
  const clamped = Math.min(100, Math.max(0, value));
  return (
    <div
      role="progressbar"
      aria-valuenow={clamped}
      aria-valuemin={0}
      aria-valuemax={100}
      className={cn("h-1 w-full overflow-hidden rounded-full bg-surface-container-highest", className)}
    >
      <div
        className={cn(
          "w-fill h-full rounded-full transition-width duration-200",
          variant === "accent" && "bg-accent-sea-glass",
          variant === "neutral" && "bg-on-surface-variant",
          variant === "destructive" && "bg-error",
        )}
        style={cssVars({ "--fill": `${clamped}%` })}
      />
    </div>
  );
}
