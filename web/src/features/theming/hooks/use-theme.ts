import { useContext } from "react";
import { ThemeContext } from "@/features/theming/theme-context";
import type { ResolvedTheme } from "@/features/theming/lib/schema";

/** The active theme, or `null` when the boot payload has not run (tests). */
export function useTheme(): ResolvedTheme | null {
  return useContext(ThemeContext).theme;
}

/** The admin preview, if one is applied. */
export function useThemePreview(): {
  preview: ResolvedTheme | null;
  isPreviewing: boolean;
  setPreview: (theme: ResolvedTheme | null) => void;
} {
  const { preview, isPreviewing, setPreview } = useContext(ThemeContext);
  return { preview, isPreviewing, setPreview };
}

/** Apply an admin preview (or `null` to restore the boot theme). */
export function useSetThemePreview(): (theme: ResolvedTheme | null) => void {
  return useContext(ThemeContext).setPreview;
}
