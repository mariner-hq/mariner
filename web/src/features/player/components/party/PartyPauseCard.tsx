import { memo } from "react";
import { Loader2, Play } from "lucide-react";
import { Avatar } from "@/components/ui/Avatar";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface PartyPauseCardProps {
  actorName: string;
  actorAvatar?: string | null;
  pausedByMe: boolean;
  /** Selects the "episode" copy instead of "movie". */
  isEpisode?: boolean;
  chromeVisible: boolean;
  /** The resume POST is in flight; the CTA disables so a second click can't double-send. */
  controlPending?: boolean;
  onResume: () => void;
}

/**
 * Center control while a participant has paused the room; it replaces the plain
 * play button (one control, not a button plus a second pill doing the same job).
 */
export const PartyPauseCard = memo(function PartyPauseCard({
  actorName,
  actorAvatar,
  pausedByMe,
  isEpisode = false,
  chromeVisible,
  controlPending = false,
  onResume,
}: PartyPauseCardProps) {
  const pausedCopy = pausedByMe
    ? isEpisode
      ? strings.party.youPausedEpisode
      : strings.party.youPaused
    : isEpisode
      ? strings.party.pausedEpisodeBy(actorName)
      : strings.party.pausedBy(actorName);
  return (
    <div
      className={cn(
        "pointer-events-none absolute inset-0 z-10 flex items-center justify-center transition-opacity duration-300",
        chromeVisible ? "opacity-100" : "opacity-0",
      )}
    >
      <div className="pointer-events-auto flex flex-col items-center gap-3 rounded-2xl border border-white/10 bg-black/70 px-7 py-5 text-center backdrop-blur-md">
        <Avatar name={actorName} src={actorAvatar} size="md" />
        <p className="text-body-lg font-body-lg font-medium text-on-media">{pausedCopy}</p>
        <button
          type="button"
          onClick={onResume}
          disabled={controlPending}
          className="flex items-center gap-2 rounded-full bg-accent-sea-glass px-5 py-2.5 text-sm font-medium text-on-primary transition-colors hover:bg-accent-sea-glass/90 disabled:cursor-not-allowed disabled:bg-accent-sea-glass/60"
        >
          {controlPending ? (
            <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
          ) : (
            <Play className="h-4 w-4 fill-current" aria-hidden="true" />
          )}
          {strings.party.resumeTogether}
        </button>
      </div>
    </div>
  );
});
