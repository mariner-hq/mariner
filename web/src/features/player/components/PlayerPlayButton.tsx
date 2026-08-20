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

/** Central play/pause overlay shown while playback is idle (07 main controls).
 *  The container is pointer-transparent so the top-bar chrome stays clickable
 *  while paused — only the button itself accepts pointer events. */
export const PlayerPlayButton = memo(function PlayerPlayButton({ visible, chromeVisible, onPlay }: PlayerPlayButtonProps) {
  if (!visible) return null;
  return (
    <div
      className={cn(
        "pointer-events-none absolute inset-0 z-10 flex items-center justify-center transition-opacity duration-300",
        chromeVisible ? "opacity-100" : "opacity-0",
      )}
    >
      <button
        type="button"
        aria-label={strings.player.play}
        onClick={onPlay}
        className="pointer-events-auto flex h-20 w-20 items-center justify-center rounded-full bg-primary-container/40 text-on-surface backdrop-blur-sm transition-all hover:scale-110 hover:bg-accent-sea-glass hover:text-on-primary"
      >
        <Play className="h-10 w-10 fill-current" />
      </button>
    </div>
  );
});
