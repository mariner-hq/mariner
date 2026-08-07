import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";
import type { CSSProperties } from "react";

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

/** Set CSS custom properties in `style` safely — React 19's CSSProperties
 *  accepts custom properties; this helper keeps the intent explicit and the
 *  values are design tokens like `--fill`, never layout properties (ADR-050). */
export function cssVars(vars: Record<`--${string}`, string>): CSSProperties {
  return vars;
}
