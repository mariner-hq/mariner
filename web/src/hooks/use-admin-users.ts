import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk, type ApiErrorBody } from "@/lib/api";
import { client } from "@/lib/client";
import { adminUserKeys, authKeys } from "@/lib/query-keys";
import { useSessions } from "@/hooks/use-sessions";
import type { components } from "@/types/api";

type UserResponse = components["schemas"]["UserResponse"];
type CreateUserRequest = components["schemas"]["CreateUserRequest"];
type UpdateUserRequest = components["schemas"]["UpdateUserRequest"];

/** Admin user list — `GET /api/v1/users` (admin only). */
export function useAdminUsers() {
  return useQuery({
    queryKey: adminUserKeys.all,
    queryFn: async () => assertOk(await client.users.list.get()),
  });
}

/** One user by id — `GET /api/v1/users/{id}` (admin or self). */
export function useAdminUser(id: string) {
  return useQuery({
    queryKey: adminUserKeys.detail(id),
    queryFn: async () => assertOk(await client.users.getById.get(id)),
    enabled: id.length > 0,
  });
}

/** The library ids a user has access to — `GET /api/v1/users/{id}/libraries`
 *  (admin or self). Lives under `adminUserKeys.settings` so the Access tab's
 *  save mutation can invalidate exactly this entry. */
export function useUserLibraries(id: string) {
  return useQuery({
    queryKey: adminUserKeys.settings(id),
    queryFn: async () => assertOk(await client.users.libraries.get(id)),
    enabled: id.length > 0,
  });
}

export function useCreateUser() {
  const queryClient = useQueryClient();
  return useMutation<UserResponse, ApiErrorBody, CreateUserRequest>({
    mutationFn: async (body) => assertOk(await client.users.list.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: adminUserKeys.all });
    },
  });
}

/** Full-replace profile + parental update — `PUT /api/v1/users/{id}`. */
export function useUpdateUser() {
  const queryClient = useQueryClient();
  return useMutation<UserResponse, ApiErrorBody, { id: string; body: UpdateUserRequest }>({
    mutationFn: async ({ id, body }) => assertOk(await client.users.update.put(id, body)),
    onSuccess: (_data, { id }) => {
      void queryClient.invalidateQueries({ queryKey: adminUserKeys.all });
      void queryClient.invalidateQueries({ queryKey: adminUserKeys.detail(id) });
      // An admin editing their own account changes the shell capsule.
      void queryClient.invalidateQueries({ queryKey: authKeys.me });
    },
  });
}

/** Replace a user's library grants — `PUT /api/v1/users/{id}/libraries`. */
export function useSetUserLibraries() {
  const queryClient = useQueryClient();
  return useMutation<void, ApiErrorBody, { id: string; libraryIds: string[] }>({
    mutationFn: async ({ id, libraryIds }) => {
      const result = await client.users.libraries.put(id, { library_ids: libraryIds });
      if (result.error) throw result.error;
    },
    onSuccess: (_data, { id }) => {
      void queryClient.invalidateQueries({ queryKey: adminUserKeys.settings(id) });
    },
  });
}

export function useDeleteUser() {
  const queryClient = useQueryClient();
  return useMutation<void, ApiErrorBody, string>({
    mutationFn: async (id) => {
      const result = await client.users.deleteById.delete(id);
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: adminUserKeys.all });
    },
  });
}

/** Most recent recorded activity per user — the admin list's "Last active"
 *  column. Reads the real `last_seen_at` (ADR-076 §5), not the session start.
 *  A user with no sessions shows a fallback in the page. */
export function useLastActiveByUser(): Map<string, number> {
  const { data: sessions } = useSessions();
  const lastActive = new Map<string, number>();
  for (const session of sessions ?? []) {
    const previous = lastActive.get(session.user_id);
    if (previous === undefined || session.last_seen_at > previous) {
      lastActive.set(session.user_id, session.last_seen_at);
    }
  }
  return lastActive;
}
