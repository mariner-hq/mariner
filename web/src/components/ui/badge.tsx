import type { HTMLAttributes } from "react";
import { cn } from "@/lib/utils";

/** Chip / badge — genre chips, role badges, status pills (design-system.md §9). */
export function Badge({
  className,
  variant = "muted",
  ...props
}: HTMLAttributes<HTMLSpanElement> & {
  variant?: "muted" | "accent" | "outline" | "destructive" | "default";
}) {
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-xs font-medium tracking-wide",
        {
          muted: "bg-surface-container-high text-on-surface-variant",
          accent: "bg-accent-sea-glass/15 text-accent-sea-glass",
          outline: "border border-outline-variant text-on-surface-variant",
          destructive: "bg-error-container text-on-error-container",
          default: "bg-secondary-container text-on-secondary-container",
        }[variant],
        className,
      )}
      {...props}
    />
  );
}
