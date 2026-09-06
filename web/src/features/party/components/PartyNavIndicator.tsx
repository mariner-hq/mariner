import { useEffect } from "react";
import { useNavigate } from "@tanstack/react-router";
import { PartyPopper, Users } from "lucide-react";
import type { ReactNode } from "react";
import { ArtImage } from "@/components/ui/ArtImage";
import { Popover, usePopoverClose } from "@/components/ui/Popover";
import { useActiveParties } from "@/features/party/hooks/use-active-parties";
import type { PartySummary } from "@/features/party/lib/party-types";
import { strings } from "@/lib/strings";

/** Round glass icon trigger matching ShellTopBar's IconTrigger. While any
 *  party is active the icon breathes toward sea-glass (party-breathe) — the
 *  only visual difference from the bell/settings triggers; hover keeps its
 *  background change (the color animation owns the text color). */
function PartyIconTrigger({ children }: { children: ReactNode }) {
  return (
    <span className="party-breathe relative flex h-10 w-10 items-center justify-center rounded-full border border-transparent text-on-surface-variant transition-colors hover:border-white/10 hover:bg-white/10 hover:text-on-surface">
      {children}
    </span>
  );
}

/** One party row — closes the popover, then lands in the lobby. */
function PartyRow({ party }: { party: PartySummary }) {
  const navigate = useNavigate();
  const popover = usePopoverClose();
  const live = party.state === "live";
  return (
    <button
      type="button"
      onClick={() => {
        popover?.close();
        void navigate({ to: "/party/$id", params: { id: party.id } });
      }}
      className="flex w-full items-center gap-3 rounded-md px-2 py-2 text-left transition-colors hover:bg-surface-container"
    >
      <ArtImage
        src={party.poster_url}
        alt=""
        className="h-12 w-8 shrink-0 rounded border border-outline-variant/30 object-cover"
      />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm font-medium text-on-surface">{party.item_title}</span>
        <span className="mt-0.5 flex items-center gap-2 text-xs text-on-surface-variant">
          <span className={live ? "flex items-center gap-1 text-accent-sea-glass" : "flex items-center gap-1"}>
            {live && <span className="h-1.5 w-1.5 rounded-full bg-current" aria-hidden="true" />}
            {live ? strings.party.live : strings.party.lobby}
          </span>
          <span className="flex items-center gap-1">
            <Users className="h-3 w-3" aria-hidden="true" />
            {party.seat_count}
          </span>
        </span>
      </span>
    </button>
  );
}

/** Refetches the visible-party list each time the dropdown opens (the
 *  popover's content mounts on open). A freshly created room's row can be a
 *  beat stale otherwise: the presence event refetches the list the moment the
 *  room appears, when the creator's seat hasn't armed yet (its lobby SSE
 *  opens ~1 s later) — so the row shows "0 watching" until the next poll even
 *  though the lobby already shows the creator. An open dropdown should show
 *  the live number, not a snapshot from before the user looked. */
function RefreshOnOpen({ refetch }: { refetch: () => Promise<unknown> }) {
  useEffect(() => {
    void refetch();
  }, [refetch]);
  return null;
}

/**
 * Nav-level party discovery (plan §10.4): a "watch together" indicator in the
 * shell top bar, listing every active party the caller can join (title, state,
 * seat count) and navigating to its lobby. Hidden entirely when no party is
 * active — the poll keeps running so a party appearing elsewhere shows up
 * within the interval (in-memory rooms; cheap).
 */
export function PartyNavIndicator() {
  const { data: parties = [], refetch } = useActiveParties();
  if (parties.length === 0) return null;

  const liveCount = parties.filter((party) => party.state === "live").length;
  return (
    <Popover
      label={strings.party.partyActiveLabel}
      contentClassName="w-72"
      trigger={
        <PartyIconTrigger>
          <PartyPopper className="h-5 w-5" />
          {liveCount > 0 && (
            <span
              className="absolute right-2 top-2 h-2.5 w-2.5 rounded-full bg-accent-sea-glass"
              aria-hidden="true"
            />
          )}
        </PartyIconTrigger>
      }
    >
      <div className="border-b border-outline-variant/30 px-3 py-2">
        <span className="text-sm font-medium text-on-surface">{strings.party.partyActiveLabel}</span>
      </div>
      <RefreshOnOpen refetch={refetch} />
      <div className="p-1.5">
        {parties.map((party) => (
          <PartyRow key={party.id} party={party} />
        ))}
      </div>
    </Popover>
  );
}
