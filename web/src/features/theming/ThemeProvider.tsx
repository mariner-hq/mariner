import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { applyTheme } from "@/features/theming/lib/apply";
import { isResolvedTheme, type ResolvedTheme } from "@/features/theming/lib/schema";
import { ThemeContext, type ThemeContextValue } from "@/features/theming/theme-context";

declare global {
  interface Window {
    /** The resolved package written by `/api/v1/theme/boot.js`. */
    __MARINER_THEME__?: ResolvedTheme;
    /** False when the server-side engine kill switch is off. */
    __MARINER_THEME_ENGINE__?: boolean;
  }
}

/** Read the boot payload. It is same-origin server data, but the runtime guard
 *  keeps a malformed/missing asset from poisoning the DOM. */
function readBootTheme(): ResolvedTheme | null {
  if (typeof window === "undefined") return null;
  const boot = window.__MARINER_THEME__;
  return isResolvedTheme(boot) ? boot : null;
}

/** Owns the active theme. The render-blocking boot script has already applied
 *  it before first paint; this provider re-applies only when needed, exposes
 *  the manifest to the SPA, and hosts the admin preview override. */
export function ThemeProvider({
  theme,
  children,
}: {
  theme?: ResolvedTheme | null;
  children: ReactNode;
}) {
  const bootFromPayload = useMemo(() => readBootTheme(), []);
  const engineEnabled = useMemo(
    () => window.__MARINER_THEME_ENGINE__ !== false,
    [],
  );
  const boot = theme ?? bootFromPayload;
  const [preview, setPreview] = useState<ResolvedTheme | null>(null);
  const resolved = preview ?? boot;
  // Track whether the last paint came from a preview, so restoring the boot
  // theme always re-applies — even when the preview shares its id (iterating
  // on the active package's own JSON).
  const paintedPreview = useRef(false);

  useEffect(() => {
    if (!resolved) return;
    if (preview) {
      applyTheme(resolved);
      paintedPreview.current = true;
      return;
    }
    // The boot payload already painted this exact package before first paint;
    // re-writing every property would force a document-wide style recalc for
    // no visual change. A preview restore always re-applies.
    if (!paintedPreview.current && document.documentElement.dataset.theme === resolved.id) {
      return;
    }
    applyTheme(resolved);
    paintedPreview.current = false;
  }, [resolved, preview]);

  const value = useMemo<ThemeContextValue>(
    () => ({
      theme: resolved,
      preview,
      isPreviewing: preview !== null,
      engineEnabled,
      setPreview,
    }),
    [resolved, preview, engineEnabled],
  );

  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}
