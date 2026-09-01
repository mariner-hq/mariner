import { SkipForward } from "lucide-react";
import { useSkipMarker } from "@/features/player/hooks/use-skip-marker";
import { strings } from "@/lib/strings";

/**
 * The skip intro/credits pill (design 07 P7.7): a floating, translucent,
 * rounded button in the bottom-right, above the controls, with a fast-forward
 * glyph and a countdown ("Skip Intro · 5s") that auto-dismisses — it never
 * auto-skips. Rendered by the shell inside the pointer-transparent stage, so
 * it opts back in with `pointer-events-auto`.
 *
 * It only ever appears when a real marker exists (embedded, detected, or
 * manual) — never a guess.
 */
export function SkipMarkerPill() {
  const { visible, kind, countdown, showcase, onSkip } = useSkipMarker();

  if (!visible || !kind) return null;

  const label =
    kind === "intro"
      ? strings.player.skipIntro(countdown)
      : showcase
        ? strings.player.skipCreditsHeadsUp
        : strings.player.skipCredits(countdown);

  return (
    <button
      type="button"
      onClick={onSkip}
      aria-label={kind === "intro" ? "Skip intro" : "Skip credits"}
      className="pointer-events-auto absolute bottom-24 right-4 z-20 flex items-center gap-2 rounded-full bg-surface-container-high/70 px-4 py-2 text-sm font-medium text-on-surface shadow-lg backdrop-blur transition-colors hover:bg-surface-container-high hover:text-accent-sea-glass"
    >
      <SkipForward className="h-4 w-4" aria-hidden />
      {label}
    </button>
  );
}
