import { useCallback, useRef } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { partyKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";
import type { PartyDetail } from "@/features/party/lib/party-types";

/**
 * Party actions. Mutations that change the room update the shared detail
 * cache and invalidate the visible-party list; transport control deliberately
 * writes nothing because the authoritative echo arrives over the SSE.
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

export function usePartyLeave() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (partyId: string) => {
      await client.party.parties.leave.post(partyId);
    },
    onSettled: (_data, _error, partyId) => {
      // Drop the stale rows on success or failure so a re-entry or rejoin
      // fetches fresh; the room may still be live for others.
      queryClient.removeQueries({ queryKey: partyKeys.detail(partyId) });
      queryClient.removeQueries({ queryKey: partyKeys.chat(partyId) });
      void queryClient.invalidateQueries({ queryKey: partyKeys.lists });
    },
  });
}

/** The one exit path: best-effort departure POST, then navigation. It never
 *  blocks on the POST — closing the room stream is the authoritative
 *  departure. */
export function usePartyExit() {
  const { mutateAsync, isPending: leaving } = usePartyLeave();
  // One departure per hook instance; a second call while the first is in
  // flight is ignored.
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

/** Play/pause/seek intent — 204, no cache write; the SSE echo is authoritative. */
export function usePartyControl() {
  return useMutation({
    mutationFn: async ({ partyId, action }: { partyId: string; action: ControlAction }) => {
      await client.party.parties.control.post(partyId, action);
    },
  });
}

/** Chat send — 204, no cache write; the echo arrives over the SSE. A rejected
 *  send must surface, and `assertOk` cannot be used because it throws on the
 *  empty 204 body. */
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
