import { useCallback, useEffect, useRef, useState } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { Check, Hand, Loader2, LogOut, PartyPopper, Play } from "lucide-react";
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
import { usePartyExit, usePartyJoin, usePartyReady, usePartyStart } from "@/features/party/hooks/use-party-actions";
import { useItemExit } from "@/features/party/hooks/use-item-exit";
import { usePartyRoom } from "@/features/party/hooks/use-party-room";
import { PARTY_LOBBY_LIVE_POLL_MS } from "@/features/party/lib/party-constants";
import { isSeatPresent, readyGate } from "@/features/party/lib/party-presence";
import { avatarUrl } from "@/features/profile/lib/avatar-art";

/** A 404/403 means the room is gone, never a transient fetch failure. */
function isPartyGone(error: unknown): boolean {
  return isApiError(error) && (error.code === "not_found" || error.code === "forbidden");
}

/** The party lobby: seats, ready, Start and Leave for a member; Join for a
 *  non-member. One cached detail row drives both views. */
export function PartyLobbyPage() {
  const { id: partyId } = useParams({ from: "/auth-guard/shell/party/$id" });
  const navigate = useNavigate();
  const { data: me } = useCurrentUser();
  const { data: party, isLoading, isError, error, refetch } = usePartyDetail(partyId, {
    // A parked live-room hub polls instead of opening the SSE (which would arm
    // the seat); a definitive gone stops the poll, transient failures keep it.
    refetchInterval: (query) => {
      if (isPartyGone(query.state.error)) return false;
      return query.state.data?.state === "live" ? PARTY_LOBBY_LIVE_POLL_MS : false;
    },
  });
  // The SSE is the seat's watching liveness, so the live hub subscribes
  // without arming it.
  const { status: roomStatus } = usePartyRoom(partyId, undefined, {
    watching: !(party?.state === "live"),
  });

  const join = usePartyJoin();
  const ready = usePartyReady();
  const start = usePartyStart();
  const { leaveParty, leaving } = usePartyExit();
  const [joinLiveOpen, setJoinLiveOpen] = useState(false);

  const myUserId = me?.id ?? "";
  const mySeat = party?.seats.find((seat) => seat.user_id === myUserId) ?? null;
  const isMember = mySeat != null && myUserId.length > 0;
  const isLive = party?.state === "live";
  // The Start gate and the Online/Away markers both count PRESENT seats.
  const { presentCount, readyCount: seatsReadyCount } = readyGate(party?.seats ?? [], myUserId);
  const everyoneReady = presentCount >= 2 && seatsReadyCount === presentCount;
  // "Watching" counts connected seats — players, not lobby viewers.
  const watchingCount = party?.seats.filter((seat) => seat.connected).length ?? 0;

  // A cold arrival at an already-live room stays on the lobby rather than
  // auto-punting, and the snapshot is per room because this component survives
  // navigation between rooms.
  const arrivalRef = useRef<{ partyId: string; liveMember: boolean }>({
    partyId: "",
    liveMember: false,
  });
  if (party && me && arrivalRef.current.partyId !== party.id) {
    arrivalRef.current = { partyId: party.id, liveMember: isMember && isLive };
  }

  // Navigate once per room going Live, guarding against the SSE merge, the
  // join/start response, and effect re-runs.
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
  // A live transition while this page is open punts to the player; a cold
  // arrival at an already-live room does not.
  useEffect(() => {
    if (!arrivalRef.current.liveMember && isMember && isLive) goLive();
  }, [isMember, isLive, goLive]);

  // Leave/error navigation goes to the item page, never the lobby.
  const exitToItem = useItemExit();
  const backToItem = useCallback(() => exitToItem(party?.item_id), [exitToItem, party?.item_id]);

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

  // The labeled Leave is explicit; browser back/forward is not intercepted
  // because a dropped seat is recoverable by rejoining.
  const handleLeave = useCallback(() => {
    void leaveParty(partyId, backToItem);
  }, [leaveParty, partyId, backToItem]);

  if (isLoading) return <LoadingState label={strings.party.title} />;

  // A definitive 404/403 beats a stale cached row, so every viewer sees the
  // ended state rather than a terminated room they can still "access".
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

  // Only a definitive 404/403 is terminal; a transient failure with no cached
  // row offers Retry instead of the ended screen.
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
  // A transient refetch failure with a cached row keeps the room on screen;
  // the next 404 flips it to the ended state.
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

  const actionError = join.isError || ready.isError || start.isError ? strings.party.actionFailed : null;
  const busy = join.isPending || ready.isPending || start.isPending || leaving;

  return (
    <div className="room-stage relative isolate mx-auto my-6 grid max-w-6xl gap-6 overflow-hidden rounded-2xl border chrome-border bg-surface-container p-6 md:grid-cols-2 md:items-center md:gap-10 md:p-10">
      <header className="min-w-0">
        <ArtImage src={party.poster_url} alt="" className="absolute inset-0 -z-10 size-full scale-125 object-cover opacity-20 blur-3xl" />
        <ArtImage src={party.poster_url} alt="" className="mb-6 aspect-poster w-40 rounded-xl object-cover shadow-2xl md:w-52" />
        <p className="flex items-center gap-2 font-semibold text-accent-sea-glass"><PartyPopper className="size-5" aria-hidden="true" />{strings.party.title}</p>
        <h1 className="browse-title mt-3 wrap-break-word text-on-surface">{party.item_title}</h1>
        <p className="mt-5 flex items-center gap-3 text-body-lg text-on-surface-variant">
          <Avatar
            name={party.created_by.display_name}
            src={avatarUrl(party.created_by.avatar_key)}
            size="sm"
          />
          {strings.party.startedBy(party.created_by.display_name)}
        </p>
      </header>

      <div className="min-w-0 rounded-2xl border chrome-border bg-surface/85 p-5 shadow-xl md:p-7">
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
                  className="flex items-center gap-3 rounded-xl bg-surface-container-high/70 p-4"
                >
                  <Avatar
                    name={seat.display_name}
                    src={avatarUrl(seat.avatar_key)}
                    size="md"
                  />
                  <span className="min-w-0 flex-1 truncate font-medium text-on-surface">
                    {seat.display_name}
                    {isMe && <span className="ml-1 text-on-surface-variant">({strings.party.you})</span>}
                  </span>
                  {isSeatPresent(seat, myUserId) ? (
                    <Badge variant="accent" dot>
                      {strings.party.online}
                    </Badge>
                  ) : (
                    <Badge variant="warning" dot>
                      {strings.party.away}
                    </Badge>
                  )}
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

          {/* Member actions — pre-live: Start needs at least two PRESENT
              seats and every present seat ready; a departed seat cannot block. */}
          {isMember && !isLive && (
            <div className="mt-6 space-y-3">
              <p className="text-center text-xs text-on-surface-variant">
                {everyoneReady
                  ? strings.party.everyoneReady
                  : strings.party.seatsReady(seatsReadyCount, presentCount)}
              </p>
              <div className="flex flex-col gap-3 sm:flex-row">
                {/* Filled until readied; then outline, so Start owns the emphasis. */}
                <Button
                  variant={mySeat.ready ? "outline" : "accent"}
                  className="gap-2 sm:flex-1"
                  onClick={handleToggleReady}
                  disabled={busy}
                >
                  {mySeat.ready ? (
                    <Check className="h-4 w-4" aria-hidden="true" />
                  ) : (
                    <Hand className="h-4 w-4" aria-hidden="true" />
                  )}
                  {mySeat.ready ? strings.party.ready : strings.party.markReady}
                </Button>
                <Button
                  variant="accent"
                  className="gap-2 sm:flex-[2]"
                  onClick={handleStart}
                  disabled={busy || !everyoneReady}
                >
                  {start.isPending ? (
                    <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                  ) : (
                    <Play className="h-4 w-4 fill-current" aria-hidden="true" />
                  )}
                  {strings.party.start}
                </Button>
              </div>
              {presentCount < 2 ? (
                <p className="text-center text-xs text-on-surface-variant">
                  {strings.party.waitingForOthers}
                </p>
              ) : !everyoneReady ? (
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

          {/* The live hub offers an explicit "Back to watching"; it does not
              arm the seat, so after the grace this view flips to Join live. */}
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
    </div>
  );
}
