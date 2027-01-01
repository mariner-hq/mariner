import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createContext } from "react";
import type { components } from "@/types/api";
import { client } from "@/lib/client";
import { assertOk, assertSuccess, isApiError, type ApiErrorBody } from "@/lib/api";
import { authKeys } from "@/lib/query-keys";
import { useQueryCacheData } from "@/hooks/use-query-cache";

type UserResponse = components["schemas"]["UserResponse"];
type LoginRequest = components["schemas"]["LoginRequest"];
type RegisterRequest = components["schemas"]["RegisterRequest"];

/** Subscribe to the protected shell's identity without starting another session request. */
export function useProtectedViewer() {
  return useQueryCacheData<UserResponse | null>(authKeys.me)?.id ?? "";
}

export class SessionRequired extends Error {
  constructor(readonly expired: boolean) {
    super("Session required");
  }
}

/** The authenticated user from the session cookie; 401 when logged out, which is what AuthGuard redirects on. */
export function useCurrentUser() {
  const cache = useQueryClient();
  return useQuery({
    queryKey: authKeys.me,
    queryFn: async ({ signal }) => {
      const result = await client.auth.me.get();
      signal.throwIfAborted();
      const previous = cache.getQueryData<UserResponse>(authKeys.me);
      if (result.response?.status === 401) {
        // A later outage must never revive a previously rejected viewer.
        if (previous) {
          cache.setQueryData(authKeys.me, null);
          cache.removeQueries({ predicate: ({ queryKey }) => queryKey[0] !== authKeys.me[0] });
        }
        throw new SessionRequired(Boolean(previous));
      }
      const current = assertOk(result);
      if (previous && previous.id !== current.id) {
        // A cookie change in another tab can bypass this tab's logout.
        // Discard viewer-scoped results before the new player's first render.
        cache.removeQueries({ predicate: ({ queryKey }) => queryKey[0] !== authKeys.me[0] });
      }
      return current;
    },
    // 401 (no session) is expected, not transient — never retry it.
    retry: false,
    networkMode: "always",
    refetchOnReconnect: true,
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

export const SignOutContext = createContext<(() => void) | null>(null);

export function useLogout(onSignedOut: (outcome: "expired" | "signed-out") => void) {
  const queryClient = useQueryClient();
  return useMutation<"expired" | "signed-out", unknown, void | { everywhereFor: string }>({
    networkMode: "always",
    mutationFn: async (target) => {
      if (target) {
        assertSuccess(await client.me.sessions.delete({ "X-Mariner-Expected-User": target.everywhereFor }));
        return "signed-out";
      }
      const result = await client.auth.logout.post();
      if (result.response?.status === 401) return "expired";
      assertSuccess(result);
      return "signed-out";
    },
    onSuccess: (outcome) => {
      queryClient.setQueryData(authKeys.me, null);
      queryClient.clear();
      // Mutation-level callbacks survive navigation away from the initiating shell.
      onSignedOut(outcome);
    },
  });
}

export function useDeviceDecision() {
  return useMutation({
    networkMode: "always",
    retry: false,
    gcTime: 0,
    mutationFn: async (body: components["schemas"]["DeviceDecision"]) => {
      const result = await client.auth.device.approve.post(body);
      assertSuccess(result);
      return body.approve;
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
