import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";
import type { CSSProperties } from "react";

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

/** Values are design tokens like `--fill`, never layout properties. */
export function cssVars(vars: Record<`--${string}`, string>): CSSProperties {
  return vars;
}
