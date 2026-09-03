import { useCallback, useEffect, useRef, useState } from "react";
import type { components } from "@/types/api";
import { usePlayer, usePlayerPosition } from "@/features/player/hooks/use-player";

type MarkersResponse = components["schemas"]["MarkersResponse"];

/** The pill appears this many seconds before an intro starts. */
const ENTRY_MARGIN = 5;
/** How early (s) the credits pill appears ahead of the outro (the product's
 *  T-30 heads-up, 2026-08-31): it prepares the viewer that the outro is near
 *  and absorbs the structural detector's small near-end imprecision. Intros
 *  are unaffected (they sit mid-episode; an early intro pill would be wrong). */
export const CREDITS_SHOWCASE_SECONDS = 30;

/** The marker currently eligible at `position`, with its seek target. */
export interface ActiveSkipMarker {
  kind: "intro" | "credits";
  /** Content-time seek target. */
  target: number;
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
      // and a click never rewinds into the credits.
      const windowEnd = Math.min(creditsEnd, Math.max(0, duration - 0.5));
      if (position >= credits.start_seconds - CREDITS_SHOWCASE_SECONDS && position <= windowEnd) {
        // Land after the credits; when they run to the file end, clamp just
        // before the end so `ended` fires and the next-up flow proceeds.
        const target = creditsEnd < duration - 2 ? creditsEnd : duration - 0.5;
        return { kind: "credits", target };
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
      return { kind: "intro", target: introEnd };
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
 * The skip-intro/credits pill visibility (MAR-045, v1 retest 2026-09-03).
 *
 * The pill is a function of the playhead: visible while inside a marker's
 * eligibility window ([start − margin, end] for intros; the T-30 heads-up
 * band through the credits for credits) and gone once the playhead passes
 * the marker's end. It never auto-dismisses — and it only shows while the
 * stream is ready (not loading/preparing/buffering): a skip needs servable
 * bytes, and a click during a load would no-op (v1 retest 2026-09-03).
 *
 * One exception: a CLICK hides it immediately for the current window (until
 * the playhead exits the window — either by passing the marker's end after
 * the skip seek, or by seeking back out). The skip seek is deterministic
 * (actions.seekExact): in-buffered targets land exactly at the marker end,
 * out-of-buffered ones restart the session there — and a skip into the
 * content's final seconds can only land at the servable tail start, which is
 * still inside the credits window. Without the click-suppression the pill
 * would nag for the remaining seconds and invite the repeat-click batching
 * the exact seek exists to kill.
 *
 * Subscribed to the 4 Hz `PlayerPositionContext`: the pill re-renders on
 * ticks while the rest of the chrome stays out of the tick path (ADR-033).
 */
export function useSkipMarker() {
  const { markers, actions, state } = usePlayer();
  const { position, duration } = usePlayerPosition();

  // A skip needs a live, attached stream: while the player is loading,
  // preparing (session start / manifest poll) or buffering (element waiting
  // on data), a click cannot land deterministically — the transport has no
  // servable bytes and the exact seek may no-op (the click-then-nothing
  // report, v1 retest 2026-09-03). Hide the pill for those states; it
  // reappears the moment the stream is ready (or after a re-anchor reload).
  const streamReady = !state.loading && !state.preparingStream && !state.buffering;

  // Latest marker + seek action through refs: the provider rebuilds its
  // actions object every render, and the pill's / shortcut's callbacks must
  // stay stable (the shortcut registration effect keys on onSkip identity).
  const activeRef = useRef<ActiveSkipMarker | null>(null);
  const seekRef = useRef(actions.seekExact);
  const [suppressed, setSuppressed] = useState(false);
  useEffect(() => {
    seekRef.current = actions.seekExact;
  }, [actions.seekExact]);

  const marker = resolveSkipMarker(markers, position, duration);
  useEffect(() => {
    activeRef.current = marker;
  }, [marker]);

  // Click-suppression lifts once the playhead exits the window (passing the
  // marker's end after the skip, or a real seek back out of it).
  useEffect(() => {
    if (suppressed && !marker) setSuppressed(false);
  }, [suppressed, marker]);

  const onSkip = useCallback(() => {
    const m = activeRef.current;
    if (!m) return;
    setSuppressed(true);
    seekRef.current(m.target);
  }, []);

  useEffect(() => {
    skipActionRef.current = onSkip;
    return () => {
      if (skipActionRef.current === onSkip) skipActionRef.current = null;
    };
  }, [onSkip]);

  const visible = streamReady && marker !== null && !suppressed;
  return {
    visible,
    kind: visible ? marker.kind : null,
    onSkip,
  };
}
