import { useCallback, useEffect, useRef, useState } from "react";
import type { components } from "@/types/api";
import { usePlayer, usePlayerPosition } from "@/features/player/hooks/use-player";

type MarkersResponse = components["schemas"]["MarkersResponse"];

/** The pill appears this many seconds before an intro starts. */
const ENTRY_MARGIN = 5;
/** How early (s) the credits pill appears: it absorbs the structural detector's
 *  near-end imprecision; intros are unaffected (they sit mid-episode). */
export const CREDITS_SHOWCASE_SECONDS = 30;

export interface ActiveSkipMarker {
  kind: "intro" | "credits";
  /** Content-time seek target. */
  target: number;
}

/** Pure eligibility resolver: the first marker of each kind wins (server
 *  precedence); credits are checked first so a stale intro cannot win. */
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
      // Eligibility [start − 30, min(end, duration − 0.5)]: the pill disappears
      // once the playhead passes the credits, so post-credit scenes keep playing
      // and a click never rewinds into them.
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

/** The active skip action, registered by the pill for the global `s` shortcut.
 *  One player exists app-wide, so a module singleton is safe; the pill clears it. */
export const skipActionRef: { current: (() => void) | null } = { current: null };

/**
 * Skip-intro/credits pill visibility: follows the playhead and shows only while
 * the stream is ready (a skip needs servable bytes). A click hides it until the
 * playhead exits the window, since a skip into the final seconds can land at the
 * servable tail inside the credits window and would otherwise nag.
 *
 * Subscribed to the 4 Hz `PlayerPositionContext` so the chrome stays out of ticks.
 */
export function useSkipMarker() {
  const { markers, actions, state } = usePlayer();
  const { position, duration } = usePlayerPosition();

  // A skip needs a live stream: while loading, preparing or buffering the
  // exact seek may no-op, so hide the pill until it re-appears ready.
  const streamReady = !state.loading && !state.preparingStream && !state.buffering;

  // Refs keep the skip callbacks stable: the provider rebuilds `actions` every
  // render, and the shortcut registration effect keys on `onSkip` identity.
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

  // Lifts once the playhead exits the window (a skip past the end, or a real
  // seek back out).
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
