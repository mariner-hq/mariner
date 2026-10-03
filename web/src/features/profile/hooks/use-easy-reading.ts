import { useCallback, useState } from "react";

/** localStorage key for the per-browser Easy Reading preference. It is a
 *  rendering aid, not a server preference: it must apply before any network
 *  round-trip and survive the profile API being unavailable. */
export const EASY_READING_KEY = "mariner.easy-reading";

function readInitial(): boolean {
  try {
    return window.localStorage.getItem(EASY_READING_KEY) === "on";
  } catch {
    // Storage unavailable (privacy mode) — default off.
    return false;
  }
}

/** Easy Reading (larger type + higher contrast). Standard and kid profiles
 *  toggle it themselves; the grandparent persona forces it on (the caller
 *  ignores the setter in that case). */
export function useEasyReading() {
  const [enabled, setEnabled] = useState(readInitial);

  const set = useCallback((value: boolean) => {
    setEnabled(value);
    try {
      window.localStorage.setItem(EASY_READING_KEY, value ? "on" : "off");
    } catch {
      // Storage unavailable — the change just doesn't persist.
    }
  }, []);

  const toggle = useCallback(() => set(!enabled), [enabled, set]);

  return { enabled, setEnabled: set, toggle };
}
