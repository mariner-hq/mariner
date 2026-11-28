/* eslint-disable react-refresh/only-export-components -- the provider and its
   hooks intentionally share one module (the hooks read the provider's
   context), matching the Easy Reading provider precedent. */
import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { applyTheme } from "@/features/theming/lib/apply";
import { isResolvedTheme, type ResolvedTheme } from "@/features/theming/lib/schema";

declare global {
  interface Window {
    /** The resolved package written by `/api/v1/theme/boot.js`. */
    __MARINER_THEME__?: ResolvedTheme;
  }
}

interface ThemeContextValue {
  theme: ResolvedTheme | null;
  /** Admin preview: apply a package without activating it. `null` restores
   *  the boot theme. No-op outside the provider (tests). */
  setPreview: (theme: ResolvedTheme | null) => void;
}

const NOOP = () => {};
const ThemeContext = createContext<ThemeContextValue>({ theme: null, setPreview: NOOP });

/** Read the boot payload. It is same-origin server data, but the runtime guard
 *  keeps a malformed/missing asset from poisoning the DOM. */
function readBootTheme(): ResolvedTheme | null {
  if (typeof window === "undefined") return null;
  const boot = window.__MARINER_THEME__;
  return isResolvedTheme(boot) ? boot : null;
}

/** Owns the active theme. The render-blocking boot script has already applied
 *  it before first paint; this provider re-applies (idempotently), exposes the
 *  manifest to the SPA, and hosts the admin preview override. */
export function ThemeProvider({
  theme,
  children,
}: {
  theme?: ResolvedTheme | null;
  children: ReactNode;
}) {
  const boot = theme ?? readBootTheme();
  const [preview, setPreview] = useState<ResolvedTheme | null>(null);
  const resolved = preview ?? boot;

  useEffect(() => {
    if (!resolved) return;
    // The boot payload already painted this exact package before first paint;
    // re-writing 117 properties would force a document-wide style recalc for
    // no visual change. Previews and a missing boot payload still apply.
    if (!preview && document.documentElement.dataset.theme === resolved.id) return;
    applyTheme(resolved);
  }, [resolved, preview]);

  const value = useMemo<ThemeContextValue>(
    () => ({ theme: resolved, setPreview }),
    [resolved],
  );

  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}

/** The active theme, or `null` when the boot payload has not run (tests). */
export function useTheme(): ResolvedTheme | null {
  return useContext(ThemeContext).theme;
}

/** Apply an admin preview (or `null` to restore the boot theme). */
export function useSetThemePreview(): (theme: ResolvedTheme | null) => void {
  return useContext(ThemeContext).setPreview;
}
