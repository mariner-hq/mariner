import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { components } from "@/types/api";
import { client } from "@/lib/client";
import { assertOk, isApiError, type ApiErrorBody } from "@/lib/api";
import { authKeys } from "@/lib/query-keys";

type UserResponse = components["schemas"]["UserResponse"];
type LoginRequest = components["schemas"]["LoginRequest"];
type RegisterRequest = components["schemas"]["RegisterRequest"];

/** The authenticated user from the session cookie; 401 when logged out, which is what AuthGuard redirects on. */
export function useCurrentUser() {
  const cache = useQueryClient();
  return useQuery({
    queryKey: authKeys.me,
    queryFn: async ({ signal }) => {
      const current = assertOk(await client.auth.me.get());
      signal.throwIfAborted();
      const previous = cache.getQueryData<UserResponse>(authKeys.me);
      if (previous && previous.id !== current.id) {
        // A cookie change in another tab can bypass this tab's logout.
        // Discard viewer-scoped results before the new player's first render.
        cache.removeQueries({ predicate: ({ queryKey }) => queryKey[0] !== authKeys.me[0] });
      }
      return current;
    },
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

/** First-run admin registration: succeeds only while no users exist. */
export function useRegister() {
  const queryClient = useQueryClient();
  return useMutation<UserResponse, unknown, RegisterRequest>({
    networkMode: "always",
    retry: false,
    mutationFn: async (body) => assertOk(await client.auth.register.post(body)).user,
    onError: async (error) => {
      if (!isApiError(error) || error.code === "no_data") {
        // The account may have committed before the response was lost.
        await queryClient.invalidateQueries({ queryKey: authKeys.registrationOpen });
      } else if (error.code === "forbidden") {
        await queryClient.cancelQueries({ queryKey: authKeys.registrationOpen });
        queryClient.setQueryData(authKeys.registrationOpen, false);
      }
    },
    onSuccess: () => {
      // The session cookie is set; refresh /auth/me so the guard lets us in.
      void queryClient.invalidateQueries({ queryKey: authKeys.me });
      // Registration is closed now — the login page must stop routing to it.
      queryClient.setQueryData(authKeys.registrationOpen, false);
    },
  });
}

/** Share a fresh result between login and registration. The write remains authoritative. */
export function useRegistrationOpen() {
  return useQuery({
    queryKey: authKeys.registrationOpen,
    queryFn: async ({ signal }) => {
      const request = await client.auth.registration_status.get({
        signal: AbortSignal.any([signal, AbortSignal.timeout(5000)]),
      });
      return assertOk(request).registration_open;
    },
    networkMode: "always",
    staleTime: 15_000,
    retry: false,
  });
}
