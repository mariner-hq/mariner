import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { components } from "@/types/api";
import { client } from "@/lib/client";
import { assertOk, type ApiErrorBody } from "@/lib/api";

type UserResponse = components["schemas"]["UserResponse"];
type LoginRequest = components["schemas"]["LoginRequest"];

/** The authenticated user (from the session cookie); 401 when not logged in. */
export function useCurrentUser() {
  return useQuery({
    queryKey: ["auth", "me"],
    queryFn: async () => assertOk(await client.auth.me.get()),
    retry: false,
  });
}

export function useLogin() {
  const queryClient = useQueryClient();
  return useMutation<UserResponse, ApiErrorBody, LoginRequest>({
    mutationFn: async (body) => {
      const result = await client.auth.login.post(body);
      return assertOk(result).user;
    },
    onSuccess: () => {
      // /auth/me is cached; invalidate so the guard sees the new session.
      void queryClient.invalidateQueries({ queryKey: ["auth", "me"] });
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
      queryClient.setQueryData(["auth", "me"], null);
      queryClient.clear();
    },
  });
}
