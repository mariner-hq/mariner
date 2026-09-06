import { useCallback, useEffect, useRef, useState } from "react";
import { useBlocker, useNavigate, useParams } from "@tanstack/react-router";
import { Check, Loader2, LogOut, PartyPopper, Play } from "lucide-react";
import { useCurrentUser } from "@/hooks/use-auth";
import { Avatar } from "@/components/ui/Avatar";
import { ArtImage } from "@/components/ui/ArtImage";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { strings } from "@/lib/strings";
import { isApiError } from "@/lib/api";
import { usePartyDetail } from "@/features/party/hooks/use-party-detail";
import { usePartyJoin, usePartyLeave, usePartyReady, usePartyStart } from "@/features/party/hooks/use-party-actions";
import { usePartyRoom } from "@/features/party/hooks/use-party-room";
import {
  shouldBlockPartyLobbyTraversal,
  type PartyTraversalAction,
} from "@/features/party/lib/party-leave-guard";
import { PARTY_LOBBY_LIVE_POLL_MS } from "@/features/party/lib/party-constants";

/** The `party` search param of a target location (the blocker's parsed
 *  `next`), or null when the URL carries none. */
function partyParamOf(search: unknown): string | null {
  if (typeof search !== "object" || search === null) return null;
  const value = (search as Record<string, unknown>).party;
  return typeof value === "string" ? value : null;
}

/** A definitive 404/403 detail response means the room is gone — never a
 *  transient fetch failure (see docs/features/party-mode.md, "Playback &
 *  content lifecycle"). Shared by the live poll (stop on gone) and the
 *  ended-state render. */
function isPartyGone(error: unknown): boolean {
  return isApiError(error) && (error.code === "not_found" || error.code === "forbidden");
}

/**
 * The party lobby (design P17.1, plan §10.1) — `/party/$id`, under the app
 * shell. Two views over one detail row:
 *
 * - Member: item art + title, the seat stack with ready states, the caller's
 *   ready toggle, Start (any seat; ≥ 2 seats), Leave.
 * - Non-member: Join — with the "already started — join live?" confirm when
 *   the party is Live (mid-session join lands at the current position).
 *
 * Live updates arrive through the room SSE (merged into the detail cache by
 * `usePartyRoom`); this page does no polling EXCEPT while parked on an
 * already-live room, where the room SSE is deliberately not opened (the SSE
 * arms the caller's seat — presence means watching) and a light detail poll
 * keeps the hub honest instead. When the room goes Live every member
 * navigates to the player (`/player/{item}?party={id}`) — from the
 * `party.live` event and from the merged state after a join/Start. A member
 * who ARRIVES at an already-live room (nav dropdown, direct URL) stays on
 * the lobby with an explicit "Back to watching" — never an auto-punt into
 * the full-bleed player. That hub seat is NOT armed: it decays after the
 * 30 s disconnect grace unless the member returns to the player ("Back to
 * watching" within the grace re-arms; after it, the view becomes Join live).
 */
export function PartyLobbyPage() {
  const { id: partyId } = useParams({ from: "/auth-guard/shell/party/$id" });
  const navigate = useNavigate();
  const { data: me } = useCurrentUser();
  const { data: party, isLoading, isError, error, refetch } = usePartyDetail(partyId, {
    // Parked on an already-LIVE room: poll the detail instead of opening the
    // room SSE — the SSE arms the caller's seat, and a member who is not in
    // the player is not watching (docs/features/party-mode.md, "Seats & the
    // disconnect grace"). The poll surfaces seat changes, the caller's own
    // grace eviction, and teardown. A definitive gone (404/403) STOPS the
    // interval — the ended state is on screen — while transient failures keep
    // polling (this page's only recovery channel, the SSE being unopened).
    refetchInterval: (query) => {
      if (isPartyGone(query.state.error)) return false;
      return query.state.data?.state === "live" ? PARTY_LOBBY_LIVE_POLL_MS : false;
    },
  });
  // Live updates merge into the detail cache; eviction/ended arrive as room
  // statuses (evicted → the seat list below no longer contains the caller,
  // which flips the view to Join). The room SSE is the seat's WATCHING
  // liveness, so the live-room hub subscribes without arming it — the caller
  // is only "present" (and countable) while in the player.
  const { status: roomStatus } = usePartyRoom(partyId, undefined, {
    watching: !(party?.state === "live"),
  });

  const join = usePartyJoin();
  const ready = usePartyReady();
  const start = usePartyStart();
  const leave = usePartyLeave();
  const [joinLiveOpen, setJoinLiveOpen] = useState(false);

  const myUserId = me?.id ?? "";
  const mySeat = party?.seats.find((seat) => seat.user_id === myUserId) ?? null;
  const isMember = mySeat != null && myUserId.length > 0;
  const isLive = party?.state === "live";
  const seatsReadyCount = party?.seats.filter((seat) => seat.ready).length ?? 0;
  // "Watching" counts CONNECTED seats (people in the player) — a seat armed
  // only by its player's room SSE. Members parked on this live lobby are not
  // watching and do not count.
  const watchingCount = party?.seats.filter((seat) => seat.connected).length ?? 0;

  // A member who ARRIVES at an already-live room lands on the lobby (a hub
  // with "Back to watching"), never an auto-punt into the full-bleed player —
  // a cold arrival (nav dropdown, refresh on a live room's lobby URL) must
  // not boot the black player stage behind the caller's back. The auto-punt
  // is kept for live TRANSITIONS while this page is open: another member
  // pressing Start, or this member's own join of a live room (both enter with
  // a non-live-member first snapshot). Snapshot per ROOM: the component
  // instance survives `/party/{id}` → `/party/{id}` navigation (the
  // nav-indicator rows), so a mount-once snapshot would judge room B by room
  // A's state — an A-era `liveMember` wrongly punts (or strands) B's arrival.
  const arrivalRef = useRef<{ partyId: string; liveMember: boolean }>({
    partyId: "",
    liveMember: false,
  });
  if (party && me && arrivalRef.current.partyId !== party.id) {
    arrivalRef.current = { partyId: party.id, liveMember: isMember && isLive };
  }

  // Navigate to the player exactly once per room going Live. Guards against
  // double-fire (the SSE merge, the join/start response, effect re-runs).
  const liveNavigationRef = useRef<string | null>(null);
  const goLive = useCallback(() => {
    if (!party || liveNavigationRef.current === party.id) return;
    liveNavigationRef.current = party.id;
    void navigate({
      to: "/player/$id",
      params: { id: party.item_id },
      search: { party: party.id },
    });
  }, [party, navigate]);
  // Covers the room going Live while this page is open (SSE merge) and a
  // join of a live room (join response) — NOT a cold arrival at a live room
  // the caller already belongs to (that lands on the lobby; see arrivalRef).
  useEffect(() => {
    if (!arrivalRef.current.liveMember && isMember && isLive) goLive();
  }, [isMember, isLive, goLive]);

  // Back-navigation after leave / from the error view: the item page is the
  // canonical parent for movies and episodes alike.
  const backToItem = useCallback(() => {
    if (party) void navigate({ to: "/item/$id", params: { id: party.item_id } });
    else void navigate({ to: "/" });
  }, [navigate, party]);

  const handleJoin = useCallback(() => {
    if (party?.state === "live") {
      setJoinLiveOpen(true);
      return;
    }
    join.mutate(partyId);
  }, [party, partyId, join]);

  const handleJoinLive = useCallback(() => {
    setJoinLiveOpen(false);
    join.mutate(partyId);
  }, [join, partyId]);

  const handleToggleReady = useCallback(() => {
    if (!mySeat) return;
    ready.mutate({ partyId, ready: !mySeat.ready });
  }, [mySeat, partyId, ready]);

  const handleStart = useCallback(() => start.mutate(partyId), [partyId, start]);

  const handleLeave = useCallback(() => {
    leave.mutate(partyId, { onSuccess: backToItem });
  }, [leave, partyId, backToItem]);

  /* ---- Confirm-before-leave: an exit out of the pre-live lobby would
     silently drop the caller's ARMED seat (the others keep waiting for
     someone who left). Every exit is held — browser back/forward AND in-app
     links (nav rail, logo, another party's row) — except the room's own live
     auto-punt into its player and the Leave button's own navigation
     (`leaveHandled`). The already-live hub seat is never armed (presence
     means watching), so leaving the hub is plain navigation (see
     docs/features/party-mode.md, "UI (web)"). ---- */
  const armedInLobby = mySeat != null && !isLive;
  const leaveNavHandledRef = useRef(false);
  const leaveNavContinueRef = useRef<() => void>(() => {});
  const lobbyBlockerShouldBlockRef = useRef<
    (args: { action: PartyTraversalAction; next?: { pathname?: string; search?: unknown } }) => boolean
  >(() => false);
  lobbyBlockerShouldBlockRef.current = (args) =>
    shouldBlockPartyLobbyTraversal({
      action: args.action,
      armedInLobby,
      leaveHandled: leaveNavHandledRef.current,
      partyId,
      // Only in-app PUSH/REPLACE carry a target the rule needs; the pure
      // rule blocks BACK/FORWARD/GO whenever armed, no location nuance.
      next:
        args.action === "PUSH" || args.action === "REPLACE"
          ? { pathname: args.next?.pathname ?? "", partyId: partyParamOf(args.next?.search) }
          : null,
    });
  const lobbyBlockerShouldBlock = useCallback(
    (args: { action: PartyTraversalAction; next?: { pathname?: string; search?: unknown } }) =>
      lobbyBlockerShouldBlockRef.current(args),
    [],
  );
  const lobbyBlocker = useBlocker({
    shouldBlockFn: lobbyBlockerShouldBlock,
    enableBeforeUnload: false,
    disabled: !armedInLobby,
    withResolver: true,
  });
  const [leaveNavOpen, setLeaveNavOpen] = useState(false);

  // A blocked traversal parks the navigation in the resolver: Leave posts
  // the departure and completes the back/forward, Cancel stays put.
  useEffect(() => {
    if (lobbyBlocker.status !== "blocked") return;
    leaveNavContinueRef.current = () => lobbyBlocker.proceed();
    setLeaveNavOpen(true);
  }, [lobbyBlocker]);

  // The room went live (another member's Start) or the seat left while the
  // confirm was up — the parked traversal is moot: cancel it and close.
  useEffect(() => {
    if (!leaveNavOpen || armedInLobby || lobbyBlocker.status !== "blocked") return;
    lobbyBlocker.reset();
    leaveNavContinueRef.current = () => {};
    setLeaveNavOpen(false);
  }, [armedInLobby, leaveNavOpen, lobbyBlocker]);

  const cancelLeaveNav = useCallback(() => {
    if (leave.isPending) return; // the departure POST is in flight — no half-cancel
    if (lobbyBlocker.status === "blocked") lobbyBlocker.reset();
    leaveNavContinueRef.current = () => {};
    setLeaveNavOpen(false);
  }, [leave.isPending, lobbyBlocker]);
  const confirmLeaveNav = useCallback(() => {
    if (leave.isPending) return;
    leaveNavHandledRef.current = true;
    leave.mutate(partyId, {
      onSuccess: () => {
        setLeaveNavOpen(false);
        leaveNavContinueRef.current();
        leaveNavContinueRef.current = () => {};
      },
      onSettled: () => {
        leaveNavHandledRef.current = false;
      },
    });
  }, [leave, partyId]);

  if (isLoading) return <LoadingState label={strings.party.title} />;

  // A definitive gone (404/403) on the detail fetch means the room no longer
  // exists. The query may still be serving a STALE cached row from before the
  // party was terminated (react-query keeps the last data across a failed
  // refetch), so the gone verdict must beat that stale row — every user sees
  // the ended state, never a terminated party they can still "access" from
  // cache.
  const detailGone = isPartyGone(error);
  if (detailGone) {
    return (
      <ErrorState
        title={strings.party.partyEnded}
        body={strings.party.endedNote}
        action={
          <Button variant="accent" onClick={backToItem}>
            {strings.party.backToItem}
          </Button>
        }
      />
    );
  }

  // A TRANSIENT detail failure (network blip, server 5xx) is NOT "the party
  // ended". Only a definitive 404/403 is terminal: with no cached row yet,
  // offer a retry instead of the dead-ended screen — a room that really was
  // torn down will 404 on the next attempt and land in the branch above
  // (this was the "dead screen after clicking a party row; refresh fixed
  // it" report — a momentary fetch failure read as the room ending).
  if (isError && !party) {
    return (
      <ErrorState
        title={strings.errorPages.serverTitle}
        body={strings.errorPages.serverBody}
        action={
          <Button variant="accent" onClick={() => void refetch()}>
            {strings.errorPages.retry}
          </Button>
        }
      />
    );
  }
  // A transient refetch failure WITH a cached row keeps the room on screen
  // (live updates still arrive over the SSE / live poll; the next 404 flips
  // to the ended state above). No data at all without an error or loading
  // state is an edge the ended view covers rather than a blank page.
  if (!party) {
    return (
      <ErrorState
        title={strings.party.partyEnded}
        body={strings.party.endedNote}
        action={
          <Button variant="accent" onClick={backToItem}>
            {strings.party.backToItem}
          </Button>
        }
      />
    );
  }

  const actionError = join.isError || ready.isError || start.isError || leave.isError ? strings.party.actionFailed : null;
  const busy = join.isPending || ready.isPending || start.isPending || leave.isPending;

  return (
    <div className="mx-auto max-w-2xl">
      <header className="mb-6">
        <p className="text-label-md uppercase tracking-wider text-on-surface-variant">{strings.party.title}</p>
        <h1 className="mt-1 text-headline-lg font-headline-lg text-on-surface">{party.item_title}</h1>
        <p className="mt-1 text-body-sm text-on-surface-variant">{strings.party.startedBy(party.created_by.display_name)}</p>
      </header>

      {roomStatus === "evicted" && !isMember && (
        <p role="alert" className="mb-4 text-body-sm text-on-surface-variant">
          {strings.party.notAMember}
        </p>
      )}
      {roomStatus === "ended" && (
        <p role="alert" className="mb-4 text-body-sm text-on-surface-variant">
          {strings.party.partyEnded}
        </p>
      )}

      <div className="flex flex-col gap-6 md:flex-row">
        <ArtImage
          src={party.poster_url}
          alt=""
          className="aspect-poster h-64 w-44 shrink-0 rounded-xl border border-outline-variant/40 object-cover md:h-80 md:w-56"
        />
        <div className="min-w-0 flex-1">
          <div className="mb-4 flex items-center gap-2">
            <Badge variant={isLive ? "accent" : "muted"}>{isLive ? strings.party.live : strings.party.lobby}</Badge>
            {isMember && <Badge variant="outline">{strings.party.watching(watchingCount)}</Badge>}
          </div>

          {/* Seat stack */}
          <ul className="space-y-2">
            {party.seats.map((seat) => {
              const isMe = seat.user_id === myUserId;
              return (
                <li
                  key={seat.user_id}
                  className="flex items-center gap-3 rounded-lg border border-outline-variant/30 bg-surface-container-high/60 p-3"
                >
                  <Avatar name={seat.display_name} size="md" />
                  <span className="min-w-0 flex-1 truncate font-medium text-on-surface">
                    {seat.display_name}
                    {isMe && <span className="ml-1 text-on-surface-variant">({strings.party.you})</span>}
                  </span>
                  {seat.connected && <span className="h-2 w-2 rounded-full bg-accent-sea-glass" aria-label={strings.party.synced} />}
                  {!isLive &&
                    (seat.ready ? (
                      <span className="flex items-center gap-1 text-xs text-accent-sea-glass">
                        <Check className="h-3.5 w-3.5" aria-hidden="true" />
                        {strings.party.ready}
                      </span>
                    ) : (
                      <span className="text-xs text-on-surface-variant">{strings.party.waiting}</span>
                    ))}
                </li>
              );
            })}
          </ul>

          {actionError && (
            <p role="alert" className="mt-4 text-body-sm text-error">
              {actionError}
            </p>
          )}

          {/* Member actions — pre-live: ready gate + Start + Leave. Start
              needs ≥ 2 seats AND every seat ready — a member still "Waiting"
              (or a seat whose tab is gone, until the sweep evicts it) blocks
              the session, so nobody is dragged into playback they didn't sign
              up for (MAR-049). */}
          {isMember && !isLive && (
            <div className="mt-6 space-y-3">
              <div className="flex items-center justify-between gap-3">
                <Button variant="outline" onClick={handleToggleReady} disabled={busy}>
                  {mySeat.ready ? (
                    <>
                      <Check className="h-4 w-4" aria-hidden="true" />
                      {strings.party.ready}
                    </>
                  ) : (
                    strings.party.waiting
                  )}
                </Button>
                <p className="text-xs text-on-surface-variant">
                  {seatsReadyCount === party.seats.length && party.seats.length >= 2
                    ? strings.party.everyoneReady
                    : strings.party.seatsReady(seatsReadyCount, party.seats.length)}
                </p>
              </div>
              <Button
                variant="accent"
                className="w-full gap-2"
                onClick={handleStart}
                disabled={busy || party.seats.length < 2 || seatsReadyCount < party.seats.length}
              >
                {start.isPending ? (
                  <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                ) : (
                  <Play className="h-4 w-4 fill-current" aria-hidden="true" />
                )}
                {strings.party.start}
              </Button>
              {party.seats.length < 2 ? (
                <p className="text-center text-xs text-on-surface-variant">
                  {strings.party.waitingForOthers}
                </p>
              ) : seatsReadyCount < party.seats.length ? (
                <p className="text-center text-xs text-on-surface-variant">
                  {strings.party.waitingForReady}
                </p>
              ) : null}
              <Button variant="ghost" className="w-full gap-2" onClick={handleLeave} disabled={busy}>
                <LogOut className="h-4 w-4" aria-hidden="true" />
                {strings.party.leave}
              </Button>
            </div>
          )}

          {/* Member actions — already-live room: the lobby is a hub, so a
              member who navigated here jumps back in explicitly (never an
              auto-punt into the player), or leaves. The hub does not arm the
              caller's seat (their player SSE is closed — they are not
              watching), so "Back to watching" works while the seat is within
              the disconnect grace; once the sweep evicts a dawdling seat the
              view flips to Join live (below). */}
          {isMember && isLive && (
            <div className="mt-6 space-y-3">
              <Button
                variant="accent"
                className="w-full gap-2"
                onClick={goLive}
                disabled={busy}
              >
                <Play className="h-4 w-4 fill-current" aria-hidden="true" />
                {strings.party.backToWatching}
              </Button>
              <Button variant="ghost" className="w-full gap-2" onClick={handleLeave} disabled={busy}>
                <LogOut className="h-4 w-4" aria-hidden="true" />
                {strings.party.leave}
              </Button>
            </div>
          )}

          {/* Non-member view */}
          {!isMember && (
            <div className="mt-6">
              <Button
                variant="default"
                className="w-full gap-2"
                onClick={handleJoin}
                disabled={join.isPending}
              >
                {join.isPending ? (
                  <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                ) : (
                  <PartyPopper className="h-4 w-4" aria-hidden="true" />
                )}
                {strings.party.join}
              </Button>
            </div>
          )}
        </div>
      </div>

      {/* Mid-session join confirm (P17.2) — a joiner is never dropped into a
          running room silently. */}
      <ConfirmDialog
        open={joinLiveOpen}
        onOpenChange={setJoinLiveOpen}
        title={strings.party.alreadyStartedTitle}
        description={strings.party.alreadyStartedBody}
        confirmLabel={strings.party.joinLive}
        busyLabel={strings.party.joinLive}
        busy={join.isPending}
        error={join.isError}
        errorMessage={strings.party.actionFailed}
        onConfirm={handleJoinLive}
      />
      {/* Leave-before-back confirm (MAR-049) — a traversal out of the pre-live
          lobby is a silent departure; the same dialog as the player's exits. */}
      <ConfirmDialog
        open={leaveNavOpen}
        onOpenChange={(open) => {
          if (!open) cancelLeaveNav();
        }}
        title={strings.party.leaveConfirmTitle}
        description={strings.party.leaveConfirmBody}
        confirmLabel={strings.party.leave}
        busyLabel={strings.party.leaving}
        busy={leave.isPending}
        error={leave.isError}
        errorMessage={strings.party.actionFailed}
        onConfirm={confirmLeaveNav}
      />
    </div>
  );
}
