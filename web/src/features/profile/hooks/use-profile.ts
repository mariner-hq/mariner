import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk, type ApiErrorBody } from "@/lib/api";
import { client } from "@/lib/client";
import { authKeys, profileKeys } from "@/lib/query-keys";
import { useCurrentUser } from "@/hooks/use-auth";
import type { components } from "@/types/api";

type ProfileResponse = components["schemas"]["ProfileResponse"];
type UpdateProfileRequest = components["schemas"]["UpdateProfileRequest"];
type ChangePasswordRequest = components["schemas"]["ChangePasswordRequest"];

/** The signed-in account's profile (persona, avatar, ceiling). The profile
 *  rides `/auth/me`; there is no second profile query. */
export function useCurrentProfile(): ProfileResponse | undefined {
  return useCurrentUser().data?.profile;
}

/** Owner-writable profile fields — `PUT /api/v1/me/profile`. */
export function useUpdateProfile() {
  const queryClient = useQueryClient();
  return useMutation<ProfileResponse, ApiErrorBody, UpdateProfileRequest>({
    mutationFn: async (body) => assertOk(await client.me.profile.put(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: authKeys.me });
    },
  });
}

/** Change the account password — `PUT /api/v1/me/password`. */
export function useChangePassword() {
  return useMutation<void, ApiErrorBody, ChangePasswordRequest>({
    mutationFn: async (body) => {
      const result = await client.me.password.put(body);
      if (result.error) throw result.error;
    },
  });
}

/** The caller's own sessions — `GET /api/v1/me/sessions`. */
export function useOwnSessions() {
  return useQuery({
    queryKey: profileKeys.sessions,
    queryFn: async () => assertOk(await client.me.sessions.get()),
  });
}

/** Revoke one of the caller's sessions — `DELETE /api/v1/me/sessions/{id}`. */
export function useRevokeOwnSession() {
  const queryClient = useQueryClient();
  return useMutation<void, ApiErrorBody, string>({
    mutationFn: async (id) => {
      const result = await client.me.sessions.deleteById.delete(id);
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: profileKeys.sessions });
    },
  });
}

/** The caller's own watch stats — `GET /api/v1/me/stats`. */
export function useMyStats() {
  return useQuery({
    queryKey: profileKeys.stats,
    queryFn: async () => assertOk(await client.me.stats.get()),
  });
}
