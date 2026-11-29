import { createContext } from "react";
import type { ResolvedTheme } from "@/features/theming/lib/schema";

/** The appearance shared by the whole app. `theme` is what should render now
 *  (a preview wins); `preview` is the admin override, if any. */
export interface ThemeContextValue {
  theme: ResolvedTheme | null;
  preview: ResolvedTheme | null;
  isPreviewing: boolean;
  /** False when an operator disabled the engine; the boot payload is the
   *  built-in default for everyone. */
  engineEnabled: boolean;
  /** Apply an admin preview, or `null` to restore the boot theme. No-op
   *  outside the provider (tests and isolated component renders). */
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
