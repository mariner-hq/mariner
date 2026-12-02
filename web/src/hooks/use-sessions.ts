import { useCallback } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { useSseEvents } from "@/hooks/use-event-source";
import { sessionKeys } from "@/lib/query-keys";

/** Every session (expired included) with its owning user — the admin Devices
 *  page's data surface.
 *
 * Live-updates on the server's `session.revoked` event. That event is
 * `Admin`-audience, so only an admin's list sees it: a standard user's own
 * session list still relies on its normal refetch. Also refetches on every
 * SSE (re)connect so a revocation missed while the stream was down heals. */
export function useSessions() {
  const queryClient = useQueryClient();
  const invalidate = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: sessionKeys.all });
  }, [queryClient]);
  useSseEvents(["session.revoked"], invalidate, invalidate);
  return useQuery({
    queryKey: sessionKeys.all,
    queryFn: async () => assertOk(await client.sessions.list.get()),
  });
}

/** Revoke a session by its opaque id — the next request using it is
 *  rejected. The raw bearer token is never serialized, so revocation keys on
 *  the session id. Refetches the session list after revocation. */
export function useRevokeSession() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      const result = await client.sessions.deleteById.delete(id);
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: sessionKeys.all });
    },
  });
}

/** Revoke every session except the caller's own — the settings page's
 *  "end all other sessions" action. The current session survives, so the
 *  admin is not logged out. Refetches the session list afterwards. */
export function useRevokeAllSessions() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async () => {
      const result = await client.sessions.list.delete();
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: sessionKeys.all });
    },
  });
}
