import { createContext } from "react";
import type { ResolvedTheme } from "@/features/theming/lib/schema";

/** Theme that renders now (a preview wins); `preview` is the admin override. */
export interface ThemeContextValue {
  theme: ResolvedTheme | null;
  preview: ResolvedTheme | null;
  isPreviewing: boolean;
  /** False when an operator disabled the engine; everyone gets the built-in default. */
  engineEnabled: boolean;
  /** Apply an admin preview, or `null` to restore; no-op outside the provider. */
  setPreview: (theme: ResolvedTheme | null) => void;
}

const NOOP = () => {};

export const ThemeContext = createContext<ThemeContextValue>({
  theme: null,
  preview: null,
  isPreviewing: false,
  engineEnabled: true,
  setPreview: NOOP,
});
