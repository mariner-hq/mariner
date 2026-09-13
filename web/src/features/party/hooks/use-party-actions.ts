import { useCallback, useRef } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { partyKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";
import type { PartyDetail } from "@/features/party/lib/party-types";

/**
 * Party actions (MAR-049) — create/join/ready/start/control/leave. Every
 * mutation that changes the room updates the shared detail cache row and
 * invalidates the visible-party list (nav dropdown + item-page affordance)
 * in one place. Transport control deliberately writes nothing to the cache:
 * the authoritative echo arrives over the room SSE (`party.transport`) — the
 * client never trusts its own write.
 */

type ControlAction = components["schemas"]["ControlAction"];

function applyPartyDetail(queryClient: ReturnType<typeof useQueryClient>, detail: PartyDetail) {
  queryClient.setQueryData(partyKeys.detail(detail.id), detail);
  void queryClient.invalidateQueries({ queryKey: partyKeys.lists });
}

/** Create a party for an item (item detail / player "watch together"). */
export function usePartyCreate() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (itemId: string): Promise<PartyDetail> => {
      const detail = assertOk(await client.party.parties.post({ item_id: itemId }));
      applyPartyDetail(queryClient, detail);
      return detail;
    },
  });
}

/** Join a party (lobby or live). */
export function usePartyJoin() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (partyId: string): Promise<PartyDetail> => {
      const detail = assertOk(await client.party.parties.join.post(partyId));
      applyPartyDetail(queryClient, detail);
      return detail;
    },
  });
}

/** Flip the caller's ready state. */
export function usePartyReady() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ partyId, ready }: { partyId: string; ready: boolean }): Promise<PartyDetail> => {
      const detail = assertOk(await client.party.parties.ready.post(partyId, { ready }));
      applyPartyDetail(queryClient, detail);
      return detail;
    },
  });
}

/** Start playback — mints the shared session and flips the room Live. */
export function usePartyStart() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (partyId: string): Promise<PartyDetail> => {
      const detail = assertOk(await client.party.parties.start.post(partyId));
      applyPartyDetail(queryClient, detail);
      return detail;
    },
  });
}

/** Leave the party. */
export function usePartyLeave() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (partyId: string) => {
      await client.party.parties.leave.post(partyId);
    },
    onSettled: (_data, _error, partyId) => {
      // The caller is leaving either way — drop the stale rows so a re-entry
      // or the rejoin affordance fetches fresh (the room may still be live for
      // others). Runs on failure too: a failed POST must not leave a dead
      // room's detail cached.
      queryClient.removeQueries({ queryKey: partyKeys.detail(partyId) });
      queryClient.removeQueries({ queryKey: partyKeys.chat(partyId) });
      void queryClient.invalidateQueries({ queryKey: partyKeys.lists });
    },
  });
}

/** The one way out of a room: best-effort departure POST, then the caller's
 *  navigation. Never blocks on the POST — closing the room stream is the
 *  authoritative departure, and a failed POST must not strand a member on a
 *  dead room. Every exit path (lobby Leave, player X/Back, mini close) uses
 *  this, so no exit can forget a bypass flag. */
export function usePartyExit() {
  const { mutateAsync, isPending: leaving } = usePartyLeave();
  // One departure per hook instance — a second call while the first is in
  // flight (double-click, a caller racing the confirm dialog) is ignored.
  const inFlightRef = useRef(false);
  const leaveParty = useCallback(
    async (partyId: string, navigateAway?: () => void) => {
      if (inFlightRef.current) return;
      inFlightRef.current = true;
      try {
        await mutateAsync(partyId);
      } catch {
        // Best-effort departure — the room stream closing completes it.
      } finally {
        inFlightRef.current = false;
      }
      navigateAway?.();
    },
    // `mutateAsync` is referentially stable across renders.
    [mutateAsync],
  );
  return { leaveParty, leaving };
}

/** Transport control — play/pause/seek intent. 204, no cache write (the
 *  authoritative transport echo arrives via the room SSE). */
export function usePartyControl() {
  return useMutation({
    mutationFn: async ({ partyId, action }: { partyId: string; action: ControlAction }) => {
      await client.party.parties.control.post(partyId, action);
    },
  });
}

/** Room chat — a text message or a reaction emoji (player surface). 204, no
 *  cache write: the message echo arrives over the room SSE (`party.chat`) and
 *  the ring backfill on reconnect rides the detail refetch. A REJECTED send
 *  must surface (the panel restores the draft and shows why) so the error body
 *  is checked explicitly — NOTE: this endpoint is 204 (no body), so the
 *  shared `assertOk` helper must NOT be used (it throws on any empty body). */
export function usePartyChatSend() {
  return useMutation({
    mutationFn: async ({
      partyId,
      kind,
      body,
    }: {
      partyId: string;
      kind: components["schemas"]["ChatKindDto"];
      body: string;
    }) => {
      const result = await client.party.parties.chat.post(partyId, { kind, body });
      if (result.error) throw result.error;
    },
  });
}
