import { useCallback, useEffect, useRef, useState } from "react";

/** localStorage key for the desktop rail-dock preference — a per-browser UI
 *  preference, so it survives reloads (same precedent as the player's
 *  subtitle appearance prefs). */
const RAIL_PREF_KEY = "mariner.shell.rail";
const RAIL_PREF_COLLAPSED = "collapsed";
const RAIL_PREF_EXPANDED = "expanded";

/** Read the persisted rail state. Only the two known literals are accepted
 *  (ADR-057: never cast untrusted storage); anything else means expanded. */
function readRailPreference(): boolean {
  try {
    return window.localStorage.getItem(RAIL_PREF_KEY) === RAIL_PREF_COLLAPSED;
  } catch {
    // Storage can be unavailable (private mode, disabled cookies) — collapsing
    // the rail is a nicety, never a hard dependency.
    return false;
  }
}

function writeRailPreference(collapsed: boolean): void {
  try {
    window.localStorage.setItem(RAIL_PREF_KEY, collapsed ? RAIL_PREF_COLLAPSED : RAIL_PREF_EXPANDED);
  } catch {
    // Same as above — a failed write must not break the toggle itself.
  }
}

/** Desktop rail dock collapse state. The AppShell owns it because the rail's
 *  width, the top bar's offset, and the content column's padding all derive
 *  from it — they must animate from one source of truth.
 *
 *  The preference is persisted from an effect (never inside the state
 *  updater, which must stay pure): the first render only hydrates from
 *  storage, later changes write through. */
export function useRailCollapsed(): [collapsed: boolean, toggle: () => void] {
  const [collapsed, setCollapsed] = useState(readRailPreference);
  const hydrated = useRef(false);
  useEffect(() => {
    if (!hydrated.current) {
      hydrated.current = true;
      return;
    }
    writeRailPreference(collapsed);
  }, [collapsed]);
  const toggle = useCallback(() => {
    setCollapsed((previous) => !previous);
  }, []);
  return [collapsed, toggle];
}
