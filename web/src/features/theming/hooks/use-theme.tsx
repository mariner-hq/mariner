/* eslint-disable react-refresh/only-export-components -- the provider and its
   hook intentionally share one module (the hook must read the provider's
   context), matching the Easy Reading provider precedent. */
import { createContext, useContext, useEffect, type ReactNode } from "react";
import { applyTheme } from "@/features/theming/lib/apply";
import { isResolvedTheme, type ResolvedTheme } from "@/features/theming/lib/schema";

declare global {
  interface Window {
    /** The resolved package written by `/api/v1/theme/boot.js`. */
    __MARINER_THEME__?: ResolvedTheme;
  }
}

const ThemeContext = createContext<ResolvedTheme | null>(null);

/** Read the boot payload. It is same-origin server data, but the runtime guard
 *  keeps a malformed/missing asset from poisoning the DOM. */
function readBootTheme(): ResolvedTheme | null {
  if (typeof window === "undefined") return null;
  const boot = window.__MARINER_THEME__;
  return isResolvedTheme(boot) ? boot : null;
}

/** Owns the active theme. The render-blocking boot script has already applied
 *  it before first paint; this provider re-applies (idempotently) and exposes
 *  the manifest to the SPA for previews/settings. */
export function ThemeProvider({
  theme,
  children,
}: {
  theme?: ResolvedTheme | null;
  children: ReactNode;
}) {
  const resolved = theme ?? readBootTheme();

  useEffect(() => {
    if (resolved) applyTheme(resolved);
  }, [resolved]);

  return <ThemeContext.Provider value={resolved}>{children}</ThemeContext.Provider>;
}

/** The active theme, or `null` when the boot payload has not run (tests). */
export function useTheme(): ResolvedTheme | null {
  return useContext(ThemeContext);
}
