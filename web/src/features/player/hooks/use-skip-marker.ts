import { useCallback, useEffect, useRef, useState } from "react";
import type { components } from "@/types/api";
import { usePlayer, usePlayerPosition } from "@/features/player/hooks/use-player";

type MarkersResponse = components["schemas"]["MarkersResponse"];

/** The pill appears a beat before the marker starts (entry margin). It does
 *  NOT linger past the marker's end: the skip target is the marker's end, so
 *  showing "Skip" after the marker is over would seek BACKWARD — a stale
 *  pill must never rewind the viewer into content they already passed. */
const ENTRY_MARGIN = 5;
/** Seconds before the pill auto-dismisses. It hides — it never auto-skips
 *  (design 07 P7.7: skipping is instant and non-destructive). */
export const SKIP_COUNTDOWN = 5;
/** How early (s) the credits pill appears as a heads-up that the episode is
 *  ending — the "T-30 showcase" (product decision, 2026-08-31): it prepares
 *  the viewer that the outro is near and absorbs the structural detector's
 *  small near-end imprecision. It shows without a countdown and persists
 *  until the playhead enters the actual credits window. Clicking still seeks
 *  to the credits' end. Intros are unaffected (they sit mid-episode; an early
 *  intro pill would be wrong). */
export const CREDITS_SHOWCASE_SECONDS = 30;

/** The marker currently eligible at `position`, with its seek target. */
export interface ActiveSkipMarker {
  kind: "intro" | "credits";
  /** Content-time seek target. */
  target: number;
  /** True while in the credits pre-window showcase ([start − 30, start − 5]):
   *  persistent pill, no countdown (see CREDITS_SHOWCASE_SECONDS). */
  showcase: boolean;
}

/** Pure eligibility resolver (unit-testable). The server orders markers by
 *  precedence per kind (manual > detection > embedded), so the first intro and
 *  first credits entry are the effective ones. Credits are checked first —
 *  their window never overlaps the intro's in practice, and near the end of a
 *  long episode a stale intro window must not win. */
export function resolveSkipMarker(
  markers: MarkersResponse | null,
  position: number,
  duration: number,
): ActiveSkipMarker | null {
  if (!markers || position < 0 || duration <= 0) return null;

  const intro = markers.markers.find((m) => m.kind === "intro" && m.end_seconds != null);
  const credits = markers.markers.find((m) => m.kind === "credits" && m.end_seconds != null);

  if (credits) {
    const creditsEnd = credits.end_seconds;
    if (creditsEnd != null) {
      // Eligibility [start − 30, min(end, duration − 0.5)]: "Skip Credits"
      // means skip the credits block (D-5) — the pill disappears the moment
      // the playhead passes the credits, so post-credit scenes keep playing
      // and a click never rewinds into the credits. The widened start is the
      // T-30 showcase (CREDITS_SHOWCASE_SECONDS).
      const windowEnd = Math.min(creditsEnd, Math.max(0, duration - 0.5));
      if (position >= credits.start_seconds - CREDITS_SHOWCASE_SECONDS && position <= windowEnd) {
        // Land after the credits; when they run to the file end, clamp just
        // before the end so `ended` fires and the next-up flow proceeds.
        const target = creditsEnd < duration - 2 ? creditsEnd : duration - 0.5;
        const showcase = position < credits.start_seconds - ENTRY_MARGIN;
        return { kind: "credits", target, showcase };
      }
    }
  }

  if (intro) {
    const introEnd = intro.end_seconds;
    if (
      introEnd != null &&
      position >= intro.start_seconds - ENTRY_MARGIN &&
      position <= introEnd
    ) {
      return { kind: "intro", target: introEnd, showcase: false };
    }
  }
  return null;
}

/** The active skip action, registered by the pill so the global `s` shortcut
 *  can trigger the same seek. Exactly one player exists app-wide (mounted at
 *  the auth-guard level), so a module singleton is safe; the pill clears it
 *  on unmount. */
export const skipActionRef: { current: (() => void) | null } = { current: null };

/**
 * The skip-intro/credits pill state machine (design 07 P7.7, MAR-045).
 *
 * Position-driven visibility lives here, subscribed to the 4 Hz
 * `PlayerPositionContext` — the pill re-renders on ticks while the rest of
 * the chrome stays out of the tick path (ADR-033).
 *
 * Rules:
 * - shows when the playhead is inside a marker's eligibility window;
 * - a 5 s countdown auto-dismisses it (hides — never auto-skips);
 * - after a skip or dismissal it stays hidden until the playhead leaves the
 *   window, so re-entry after real seeking shows it again (no permanent
 *   suppression, no nagging);
 * - clicking seeks to the marker's end via the mode-aware transport.
 */
export function useSkipMarker() {
  const { markers, actions } = usePlayer();
  const { position, duration } = usePlayerPosition();

  const [visible, setVisible] = useState(false);
  const [countdown, setCountdown] = useState(SKIP_COUNTDOWN);
  const [suppressed, setSuppressed] = useState(false);
  const activeRef = useRef<ActiveSkipMarker | null>(null);
  // Latest seek action through a ref: the provider rebuilds its actions
  // object every render, and the pill's callbacks must stay stable (the
  // shortcut registration effect keys on onSkip identity).
  const seekRef = useRef(actions.seek);
  useEffect(() => {
    seekRef.current = actions.seek;
  }, [actions.seek]);

  const marker = resolveSkipMarker(markers, position, duration);
  const showcase = marker?.showcase ?? false;

  // Leave-the-window clears suppression (re-entry allowed after real seeking).
  useEffect(() => {
    if (suppressed && !marker) setSuppressed(false);
  }, [suppressed, marker]);

  useEffect(() => {
    if (marker) activeRef.current = marker;
  }, [marker]);

  useEffect(() => {
    if (!marker || suppressed) {
      setVisible(false);
      return;
    }
    setVisible(true);
  }, [marker, suppressed]);

  // Countdown: reset whenever the pill (re)appears; at zero it dismisses.
  // The credits T-30 showcase shows without a countdown — it persists as a
  // heads-up until the playhead enters the actual credits window, where the
  // countdown takes over.
  useEffect(() => {
    if (!visible || showcase) return;
    setCountdown(SKIP_COUNTDOWN);
    const interval = setInterval(() => {
      setCountdown((c) => {
        if (c <= 1) {
          clearInterval(interval);
          setSuppressed(true);
          return 0;
        }
        return c - 1;
      });
    }, 1000);
    return () => clearInterval(interval);
  }, [visible, showcase]);

  const onSkip = useCallback(() => {
    const m = activeRef.current;
    if (!m) return;
    setSuppressed(true);
    setVisible(false);
    seekRef.current(m.target);
  }, []);

  useEffect(() => {
    skipActionRef.current = onSkip;
    return () => {
      if (skipActionRef.current === onSkip) skipActionRef.current = null;
    };
  }, [onSkip]);

  return {
    visible,
    kind: visible ? activeRef.current?.kind ?? null : null,
    countdown,
    showcase,
    onSkip,
  };
}
