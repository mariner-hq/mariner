import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { components } from "../types/api";
import { api, type ApiErrorBody } from "../lib/api";

type UserResponse = components["schemas"]["UserResponse"];
type LoginRequest = components["schemas"]["LoginRequest"];

/** The authenticated user (from the session cookie); 401 when not logged in. */
export function useCurrentUser() {
  return useQuery({
    queryKey: ["auth", "me"],
    queryFn: async () => {
      const { data, error } = await api.GET("/api/v1/auth/me", {});
      if (error) throw error;
      // The response schema for /auth/me is UserResponse — the guard above
      // guarantees data is set, so assert instead of casting.
      return data!;
    },
    retry: false,
  });
}

export function useLogin() {
  const queryClient = useQueryClient();
  return useMutation<UserResponse, ApiErrorBody, LoginRequest>({
    mutationFn: async (body) => {
      const { data, error } = await api.POST("/api/v1/auth/login", { body });
      if (error) throw error;
      return data!.user;
    },
    onSuccess: () => {
      // /auth/me is cached; invalidate so the guard sees the new session.
      queryClient.invalidateQueries({ queryKey: ["auth", "me"] });
    },
  });
}

export function useLogout() {
  const queryClient = useQueryClient();
  return useMutation<unknown, ApiErrorBody>({
    mutationFn: async () => {
      const { error } = await api.POST("/api/v1/auth/logout", {});
      if (error) throw error;
    },
    onSuccess: () => {
      queryClient.setQueryData(["auth", "me"], null);
      queryClient.clear();
    },
  });
}
