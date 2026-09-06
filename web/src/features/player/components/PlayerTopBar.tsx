import { memo } from "react";
import { ArrowLeft, MonitorPlay, Users, X } from "lucide-react";
import { Avatar } from "@/components/ui/Avatar";
import { Badge } from "@/components/ui/Badge";
import { PartyChatTrigger } from "@/features/player/components/party/PartyChatTrigger";
import type { PartySeat } from "@/features/party/lib/party-types";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface PlayerTopBarProps {
  /** Primary title — the movie name, or the SHOW name for a TV episode. */
  title: string;
  /** Season/episode ref (`S1E1`) for TV episodes; empty for movies. */
  episodeLabel: string;
  /** Episode name for TV episodes (empty for movies) — shown after the ref:
   *  `Show (S1E1): Episode`. */
  episodeName: string;
  /** Chrome fade — mirrors the bottom controls' auto-hide state. */
  chromeVisible: boolean;
  onBack: () => void;
  onClose: () => void;
  /** Party mode (MAR-049): the presence cluster next to Close — who's
   *  watching (avatar stack + count) and the synced state while playing. When
   *  present, Close acts as Leave (the page leaves the party before
   *  navigating), so the button's accessible label says so. */
  party?: { seats: PartySeat[]; playing: boolean } | undefined;
  /** Live-room chat affordance (between the presence cluster and Close). */
  chat?: { partyId: string; open: boolean; onOpen: () => void } | undefined;
}

/** Player top bar — back, title + episode label, device line, close (07).
 *  The device line is local-browser playback only until real device
 *  discovery exists (MAR-075); the cast surface is kept in the repo,
 *  unrendered, for when it lands. */
export const PlayerTopBar = memo(function PlayerTopBar({
  title,
  episodeLabel,
  episodeName,
  chromeVisible,
  onBack,
  onClose,
  party,
  chat,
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
            {episodeLabel ? strings.player.episodeTitle(title, episodeLabel, episodeName) : title}
          </h1>
          <p className="mt-1 flex items-center gap-1 text-label-md text-on-surface-variant">
            <MonitorPlay className="h-4 w-4" aria-hidden="true" />
            <span>{strings.player.watchingOn(strings.player.thisBrowser)}</span>
          </p>
        </div>
      </div>
      <div className="flex items-center gap-1 md:gap-2.5">
        {/* Watch-together presence (MAR-049): seat avatars + count on the same
            line as Close (never a row under the bar), with the synced state
            while the room plays. Purely presentational — nothing here is
            interactive. */}
        {party && (
          <div className="flex items-center gap-1.5">
            {party.playing && (
              <Badge variant="accent" className="hidden gap-1 sm:flex">
                <span className="h-1.5 w-1.5 rounded-full bg-current" aria-hidden="true" />
                {strings.party.synced}
              </Badge>
            )}
            <span
              className="flex -space-x-2"
              aria-label={strings.party.watching(party.seats.length)}
            >
              {party.seats.map((seat) => (
                <Avatar
                  key={seat.user_id}
                  name={seat.display_name}
                  size="sm"
                  className="h-7 w-7 border-2 border-black/60"
                />
              ))}
            </span>
            <span className="flex h-7 items-center gap-1 rounded-full bg-black/50 px-2 text-xs text-on-surface backdrop-blur">
              <Users className="h-3 w-3" aria-hidden="true" />
              {party.seats.length}
            </span>
          </div>
        )}
        {/* Room chat (party-live only) — between presence and Close. The
            trigger self-subscribes to the chat cache for its unread dot. */}
        {chat && <PartyChatTrigger partyId={chat.partyId} open={chat.open} onOpen={chat.onOpen} />}
        <button
          type="button"
          aria-label={party ? strings.party.leaveParty : strings.player.close}
          onClick={onClose}
          className="rounded-full p-unit text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass"
        >
          <X className="h-6 w-6" />
        </button>
      </div>
    </div>
  );
});
