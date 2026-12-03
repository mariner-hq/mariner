import { SkipForward } from "lucide-react";
import { useSkipMarker } from "@/features/player/hooks/use-skip-marker";
import { strings } from "@/lib/strings";

/**
 * The skip intro/credits pill floats over the stage's bottom-right and opts back
 * into the pointer-transparent stage with `pointer-events-auto`. It is visible
 * only while the playhead is inside a real marker's window (a click hides it for
 * that window) — never for a guess.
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
