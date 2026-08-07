import { memo } from "react";
import { SkipForward } from "lucide-react";
import { strings } from "@/lib/strings";

export interface SkipIntroPillProps {
  visible: boolean;
  onSkip: () => void;
}

/** Skip-intro pill over the video (07 skip intro). */
export const SkipIntroPill = memo(function SkipIntroPill({ visible, onSkip }: SkipIntroPillProps) {
  if (!visible) return null;
  return (
    <button
      type="button"
      onClick={onSkip}
      className="absolute right-6 top-20 z-20 flex items-center gap-2 rounded-lg bg-surface-container-high/90 px-4 py-2 text-sm font-medium text-on-surface shadow-lg backdrop-blur transition-colors hover:text-accent-sea-glass"
    >
      <SkipForward className="h-4 w-4 fill-current" aria-hidden="true" />
      {strings.player.skipIntro}
    </button>
  );
});
