import type { HTMLAttributes } from "react";
import { cn } from "@/lib/utils";

/** Chip / badge — genre chips, role badges, status pills (design-system.md §9). */
export function Badge({
  className,
  variant = "muted",
  dot = false,
  children,
  ...props
}: HTMLAttributes<HTMLSpanElement> & {
  variant?: "muted" | "accent" | "warning" | "outline" | "destructive" | "default";
  /** Leading state dot on the current text color (presence/status pills). */
  dot?: boolean;
}) {
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-xs font-medium tracking-wide",
        {
          muted: "bg-surface-container-high text-on-surface-variant",
          accent: "bg-accent-sea-glass/15 text-accent-sea-glass",
          warning: "bg-warning/15 text-warning",
          outline: "border border-outline-variant text-on-surface-variant",
          destructive: "bg-error-container text-on-error-container",
          default: "bg-secondary-container text-on-secondary-container",
        }[variant],
        className,
      )}
      {...props}
    >
      {dot && <span className="h-1.5 w-1.5 rounded-full bg-current" aria-hidden="true" />}
      {children}
    </span>
  );
}
