/* eslint-disable react-refresh/only-export-components -- the provider and its
   hook/const intentionally share one module (the hook must read the provider's
   context), matching the shadcn-style precedent. */
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useState,
  type ReactNode,
} from "react";

/** localStorage key for the per-browser Easy Reading preference. It is a
 *  rendering aid, not a server preference: it must apply before any network
 *  round-trip and survive the profile API being unavailable. */
export const EASY_READING_KEY = "mariner.easy-reading";

interface EasyReadingValue {
  enabled: boolean;
  setEnabled: (value: boolean) => void;
  toggle: () => void;
}

/** Single owner of the Easy Reading flag: one provider so the shell toggle and
 *  the profile page switch can never disagree (ADR-039). The default is inert
 *  so a component rendered outside the provider (tests) never crashes. */
const EasyReadingContext = createContext<EasyReadingValue>({
  enabled: false,
  setEnabled: () => {},
  toggle: () => {},
});

function readInitial(): boolean {
  try {
    return window.localStorage.getItem(EASY_READING_KEY) === "on";
  } catch {
    // Storage unavailable (privacy mode) — default off.
    return false;
  }
}

/** Owns the flag, its localStorage persistence, and the global
 *  `data-reading` attribute (so every consumer observes one value). */
export function EasyReadingProvider({ children }: { children: ReactNode }) {
  const [enabled, setEnabledState] = useState(readInitial);

  const setEnabled = useCallback((value: boolean) => {
    setEnabledState(value);
    try {
      window.localStorage.setItem(EASY_READING_KEY, value ? "on" : "off");
    } catch {
      // Storage unavailable — the change just doesn't persist.
    }
  }, []);

  const toggle = useCallback(() => setEnabled(!enabled), [enabled, setEnabled]);

  useEffect(() => {
    document.documentElement.dataset.reading = enabled ? "on" : "off";
    return () => {
      delete document.documentElement.dataset.reading;
    };
  }, [enabled]);

  return (
    <EasyReadingContext.Provider value={{ enabled, setEnabled, toggle }}>
      {children}
    </EasyReadingContext.Provider>
  );
}

/** Easy Reading state shared by the shell toggle and the profile page. */
export function useEasyReading(): EasyReadingValue {
  return useContext(EasyReadingContext);
}
