import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { components } from "@/types/api";
import { client } from "@/lib/client";
import { assertOk, isApiError, type ApiErrorBody } from "@/lib/api";
import { authKeys } from "@/lib/query-keys";

type UserResponse = components["schemas"]["UserResponse"];
type LoginRequest = components["schemas"]["LoginRequest"];
type RegisterRequest = components["schemas"]["RegisterRequest"];

/** The authenticated user (from the session cookie); errors when logged out
 *  (401) — AuthGuard redirects to /login on that error. */
export function useCurrentUser() {
  return useQuery({
    queryKey: authKeys.me,
    queryFn: async () => assertOk(await client.auth.me.get()),
    // 401 (no session) is expected, not transient — never retry it.
    retry: false,
  });
}

export function useLogin() {
  const queryClient = useQueryClient();
  return useMutation<UserResponse, ApiErrorBody, LoginRequest>({
    mutationFn: async (body) => assertOk(await client.auth.login.post(body)).user,
    onSuccess: () => {
      // /auth/me is cached; invalidate so the guard sees the new session.
      void queryClient.invalidateQueries({ queryKey: authKeys.me });
    },
  });
}

export function useLogout() {
  const queryClient = useQueryClient();
  return useMutation<void, ApiErrorBody>({
    mutationFn: async () => {
      await client.auth.logout.post();
    },
    onSuccess: () => {
      queryClient.setQueryData(authKeys.me, null);
      queryClient.clear();
    },
  });
}

/** First-run admin registration (MAR-032): succeeds only while no users exist. */
export function useRegister() {
  const queryClient = useQueryClient();
  return useMutation<UserResponse, ApiErrorBody, RegisterRequest>({
    mutationFn: async (body) => assertOk(await client.auth.register.post(body)).user,
    onSuccess: () => {
      // The session cookie is set; refresh /auth/me so the guard lets us in.
      void queryClient.invalidateQueries({ queryKey: authKeys.me });
      // Registration is closed now — the login page must stop routing to it.
      queryClient.setQueryData(authKeys.registrationOpen, false);
    },
  });
}

/** First-run detection (MAR-032): the backend exposes no "zero users" signal,
 *  so probe /auth/register with an invalid payload. The user-count check runs
 *  before password validation, so 422 means registration is still open and
 *  403 means it closed; validation runs before the insert, so the probe can
 *  never create an account. Network errors resolve to "closed" so the login
 *  form still renders when the server is unreachable. */
export function useRegistrationOpen() {
  return useQuery({
    queryKey: authKeys.registrationOpen,
    queryFn: async () => {
      try {
        assertOk(await client.auth.register.post({ username: "probe", password: "x" }));
        // 201 is unreachable (short passwords are rejected before insert),
        // but a success would mean registration is open.
        return true;
      } catch (error) {
        return isApiError(error) && error.code === "unprocessable_entity";
      }
    },
    // A closed server answers every probe with 403 — don't re-POST on every
    // login visit or window focus. The register mutation flips the cache to
    // false itself once the first admin exists, so a few minutes of staleness
    // only affects the first-run → registered transition, which the mutation
    // already covers. The queryFn resolves a boolean on every path (errors
    // included), so there is nothing to retry.
    staleTime: 5 * 60 * 1000,
  });
}
