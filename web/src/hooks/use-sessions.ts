import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { sessionKeys } from "@/lib/query-keys";

/** Every session (expired included) with its owning user — the admin Devices
 *  page's data surface. */
export function useSessions() {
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
