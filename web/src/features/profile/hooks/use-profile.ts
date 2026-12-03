import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk, type ApiErrorBody } from "@/lib/api";
import { client } from "@/lib/client";
import { reloadDocument } from "@/lib/navigation";
import { useThemeEngineEnabled } from "@/features/theming/hooks/use-theme";
import { authKeys, profileKeys } from "@/lib/query-keys";
import { useCurrentUser } from "@/hooks/use-auth";
import type { components } from "@/types/api";

type ProfileResponse = components["schemas"]["ProfileResponse"];
type UpdateProfileRequest = components["schemas"]["UpdateProfileRequest"];
type UpdateThemeRequest = components["schemas"]["UpdateThemeRequest"];
type ChangePasswordRequest = components["schemas"]["ChangePasswordRequest"];

/** The profile rides `/auth/me`; there is no second profile query. */
export function useCurrentProfile(): ProfileResponse | undefined {
  return useCurrentUser().data?.profile;
}

export function useUpdateProfile() {
  const queryClient = useQueryClient();
  return useMutation<ProfileResponse, ApiErrorBody, UpdateProfileRequest>({
    mutationFn: async (body) => assertOk(await client.me.profile.put(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: authKeys.me });
    },
  });
}

/** A full reload is deliberate: the theme is resolved by the server's boot
 *  payload before first paint, so it must be re-fetched through that boundary. */
export function useSetMyTheme() {
  const queryClient = useQueryClient();
  const engineEnabled = useThemeEngineEnabled();
  return useMutation<ProfileResponse, ApiErrorBody, UpdateThemeRequest>({
    mutationFn: async (body) => assertOk(await client.me.theme.put(body)),
    onSuccess: () => {
      if (engineEnabled) {
        // The reload discards the cache; invalidating first only aborts a fetch.
        reloadDocument();
        return;
      }
      // Engine disabled: a reload would repaint the same default for no reason.
      void queryClient.invalidateQueries({ queryKey: authKeys.me });
    },
  });
}

export function useChangePassword() {
  return useMutation<void, ApiErrorBody, ChangePasswordRequest>({
    mutationFn: async (body) => {
      const result = await client.me.password.put(body);
      if (result.error) throw result.error;
    },
  });
}

export function useMyStats() {
  return useQuery({
    queryKey: profileKeys.stats,
    queryFn: async () => assertOk(await client.me.stats.get()),
  });
}
