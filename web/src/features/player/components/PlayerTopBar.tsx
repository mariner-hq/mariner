import { memo } from "react";
import { ArrowLeft, MonitorPlay, X } from "lucide-react";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface PlayerTopBarProps {
  title: string;
  episodeLabel: string;
  /** Chrome fade — mirrors the bottom controls' auto-hide state. */
  chromeVisible: boolean;
  onBack: () => void;
  onClose: () => void;
}

/** Player top bar — back, title + episode label, device line, close (07).
 *  The device line is local-browser playback only until real device
 *  discovery exists (MAR-075); the cast surface is kept in the repo,
 *  unrendered, for when it lands. */
export const PlayerTopBar = memo(function PlayerTopBar({
  title,
  episodeLabel,
  chromeVisible,
  onBack,
  onClose,
}: PlayerTopBarProps) {
  return (
    <div
      // When the chrome auto-hides, the top bar must stop being interactive:
      // opacity alone would leave invisible buttons clickable and tab-focusable.
      inert={!chromeVisible}
      className={cn(
        "absolute left-0 top-0 z-10 flex w-full items-start justify-between p-gutter-desktop transition-opacity duration-300",
        chromeVisible ? "pointer-events-auto opacity-100" : "pointer-events-none opacity-0",
      )}
    >
      <div className="flex items-center gap-unit">
        <button
          type="button"
          aria-label={strings.player.back}
          onClick={onBack}
          className="rounded-full p-unit text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass"
        >
          <ArrowLeft className="h-6 w-6" />
        </button>
        <div>
          <h1 className="m-0 text-headline-md font-headline-md tracking-tight text-on-surface">
            {episodeLabel ? strings.player.episodeTitle(title, episodeLabel) : title}
          </h1>
          <p className="mt-1 flex items-center gap-1 text-label-md text-on-surface-variant">
            <MonitorPlay className="h-4 w-4" aria-hidden="true" />
            <span>{strings.player.watchingOn(strings.player.thisBrowser)}</span>
          </p>
        </div>
      </div>
      <div className="flex items-center gap-1">
        <button
          type="button"
          aria-label={strings.player.close}
          onClick={onClose}
          className="rounded-full p-unit text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass"
        >
          <X className="h-6 w-6" />
        </button>
      </div>
    </div>
  );
});
