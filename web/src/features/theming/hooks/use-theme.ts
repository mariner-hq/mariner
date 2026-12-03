import { useContext } from "react";
import { ThemeContext } from "@/features/theming/theme-context";
import type { ResolvedTheme } from "@/features/theming/lib/schema";

/** `null` before the boot payload has run (tests). */
export function useTheme(): ResolvedTheme | null {
  return useContext(ThemeContext).theme;
}

export function useThemePreview(): {
  preview: ResolvedTheme | null;
  isPreviewing: boolean;
  setPreview: (theme: ResolvedTheme | null) => void;
} {
  const { preview, isPreviewing, setPreview } = useContext(ThemeContext);
  return { preview, isPreviewing, setPreview };
}

export function useThemeEngineEnabled(): boolean {
  return useContext(ThemeContext).engineEnabled;
}

/** `null` restores the boot theme. */
export function useSetThemePreview(): (theme: ResolvedTheme | null) => void {
  return useContext(ThemeContext).setPreview;
}
