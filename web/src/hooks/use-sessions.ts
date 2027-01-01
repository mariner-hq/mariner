import { PAGE_SIZE } from "@/lib/list-page";
import { useCallback } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { useSseEvents } from "@/hooks/use-event-source";
import { sessionKeys } from "@/lib/query-keys";

/** One admin session page, expired sessions included. Refresh the series on
 * revocation or SSE reconnect. */
export function useSessions(offset = 0) {
  const queryClient = useQueryClient();
  const invalidate = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: sessionKeys.all });
  }, [queryClient]);
  useSseEvents(["session.revoked"], invalidate, invalidate);
  return useQuery({
    queryKey: sessionKeys.page(offset),
    queryFn: async () => assertOk(await client.sessions.list.get({ offset, limit: PAGE_SIZE })),
  });
}

/** Revoke a session by its opaque id; the raw bearer token is never serialized,
 *  so revocation keys on the session id. */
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

/** Revoke every session except the caller's own, so the admin is not logged out. */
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
