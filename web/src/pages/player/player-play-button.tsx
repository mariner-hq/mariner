import { memo } from "react";
import { Play } from "lucide-react";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface PlayerPlayButtonProps {
  /** Whether the central overlay renders (paused, not on next-up/recap). */
  visible: boolean;
  /** Chrome fade — mirrors the top bar / controls auto-hide state. */
  chromeVisible: boolean;
  onPlay: () => void;
}

/** Central play/pause overlay shown while playback is idle (07 main controls). */
export const PlayerPlayButton = memo(function PlayerPlayButton({ visible, chromeVisible, onPlay }: PlayerPlayButtonProps) {
  if (!visible) return null;
  return (
    <div className={cn("absolute inset-0 z-10 flex items-center justify-center transition-opacity duration-300", chromeVisible ? "opacity-100" : "pointer-events-none opacity-0")}>
      <button
        type="button"
        aria-label={strings.player.play}
        onClick={onPlay}
        className="flex h-20 w-20 items-center justify-center rounded-full bg-primary-container/40 backdrop-blur-sm transition-all hover:scale-105 hover:bg-primary-container/60"
      >
        <Play className="h-10 w-10 fill-current" />
      </button>
    </div>
  );
});
