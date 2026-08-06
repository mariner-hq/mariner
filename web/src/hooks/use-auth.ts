import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { components } from "@/types/api";
import { client } from "@/lib/client";
import { assertOk, type ApiErrorBody } from "@/lib/api";
import { DEMO_MODE } from "@/lib/demo-mode";
import { mockUsers } from "@/lib/mock";
import { authKeys } from "@/lib/query-keys";

type UserResponse = components["schemas"]["UserResponse"];
type LoginRequest = components["schemas"]["LoginRequest"];
type RegisterRequest = components["schemas"]["RegisterRequest"];

/** The authenticated user (from the session cookie); 401 when not logged in.
 *  In DEMO_MODE a mock admin stands in — no backend required. */
export function useCurrentUser() {
  return useQuery({
    queryKey: authKeys.me,
    queryFn: async () => {
      if (DEMO_MODE) return mockUsers[0];
      return assertOk(await client.auth.me.get());
    },
    retry: false,
  });
}

export function useLogin() {
  const queryClient = useQueryClient();
  return useMutation<UserResponse, ApiErrorBody, LoginRequest>({
    mutationFn: async (body) => {
      // DEMO_MODE lives at the session boundary: pages never branch on it.
      if (DEMO_MODE) return mockUsers[0];
      const result = await client.auth.login.post(body);
      return assertOk(result).user;
    },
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
    mutationFn: async (body) => {
      if (DEMO_MODE) return mockUsers[0];
      const result = await client.auth.register.post(body);
      return assertOk(result).user;
    },
    onSuccess: () => {
      // The session cookie is set; refresh /auth/me so the guard lets us in.
      void queryClient.invalidateQueries({ queryKey: authKeys.me });
    },
  });
}
