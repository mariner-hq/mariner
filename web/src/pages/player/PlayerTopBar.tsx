import { memo } from "react";
import { ArrowLeft, Cast, ListVideo, X } from "lucide-react";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface PlayerTopBarProps {
  title: string;
  episodeLabel: string;
  /** Cast target (e.g. "Living Room TV"); `strings.player.watchingOn` is applied inside. */
  castDeviceName: string;
  /** Chrome fade — mirrors the bottom controls' auto-hide state. */
  chromeVisible: boolean;
  onBack: () => void;
  onClose: () => void;
  onOpenCast: () => void;
  onOpenChapters: () => void;
}

/** Player top bar — back, title + episode label, cast target, chapters, close (07). */
export const PlayerTopBar = memo(function PlayerTopBar({
  title,
  episodeLabel,
  castDeviceName,
  chromeVisible,
  onBack,
  onClose,
  onOpenCast,
  onOpenChapters,
}: PlayerTopBarProps) {
  return (
    <div
      // When the chrome auto-hides, the top bar must stop being interactive:
      // opacity alone would leave invisible buttons clickable and tab-focusable.
      inert={!chromeVisible}
      className={cn(
        "absolute left-0 top-0 z-10 flex w-full items-start justify-between p-gutter-desktop transition-opacity duration-300",
        chromeVisible ? "opacity-100" : "pointer-events-none opacity-0",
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
            {strings.player.episodeTitle(title, episodeLabel)}
          </h1>
          <button
            type="button"
            onClick={onOpenCast}
            className="mt-1 flex items-center gap-1 text-label-md text-on-surface-variant transition-colors hover:text-accent-sea-glass"
          >
            <Cast className="h-4 w-4" aria-hidden="true" />
            <span>{strings.player.watchingOn(castDeviceName)}</span>
          </button>
        </div>
      </div>
      <div className="flex items-center gap-1">
        <button
          type="button"
          aria-label={strings.player.chapters}
          onClick={onOpenChapters}
          className="rounded-full p-unit text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass"
        >
          <ListVideo className="h-6 w-6" />
        </button>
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
