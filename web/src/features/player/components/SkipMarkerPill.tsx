import { SkipForward } from "lucide-react";
import { useSkipMarker } from "@/features/player/hooks/use-skip-marker";
import { strings } from "@/lib/strings";

/**
 * The skip intro/credits pill (MAR-045): a floating, translucent, rounded
 * button in the bottom-right, ABOVE the controls/seek bar (`bottom-32` — a
 * clear margin over the progress bar, v1 feedback 2026-09-02) and clear of
 * the stage's right edge (`right-8`, v1 retest 2026-09-03), with a
 * fast-forward glyph.
 * It is visible while the playhead is inside the marker's eligibility window
 * and disappears only when the playhead leaves it (v1 feedback 2026-09-02 —
 * no countdown, no auto-dismiss; a click hides it for the current window).
 * Rendered by the shell inside the pointer-transparent stage, so it opts
 * back in with `pointer-events-auto`.
 *
 * It only ever appears when a real marker exists (embedded, detected, or
 * manual) — never a guess.
 */
export function SkipMarkerPill() {
  const { visible, kind, onSkip } = useSkipMarker();

  if (!visible || !kind) return null;

  const label = kind === "intro" ? strings.player.skipIntro : strings.player.skipCredits;

  return (
    <button
      type="button"
      onClick={onSkip}
      aria-label={kind === "intro" ? "Skip intro" : "Skip credits"}
      className="pointer-events-auto absolute bottom-32 right-8 z-20 flex items-center gap-2 rounded-full bg-surface-container-high/70 px-5 py-2.5 text-base font-medium text-on-surface shadow-lg backdrop-blur transition-colors hover:bg-surface-container-high hover:text-accent-sea-glass"
    >
      <SkipForward className="h-5 w-5" aria-hidden />
      {label}
    </button>
  );
}
