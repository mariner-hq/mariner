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

/** Set the caller's per-user theme override — `PUT /api/v1/me/theme`. A full
 *  reload is deliberate: the theme is resolved by the server's boot payload
 *  before first paint, so it must be re-fetched through that boundary. */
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
      // Engine disabled: store the preference, but a reload would repaint the
      // same default and throw away the page for no visible change.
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

/** The caller's own watch stats — `GET /api/v1/me/stats`. */
export function useMyStats() {
  return useQuery({
    queryKey: profileKeys.stats,
    queryFn: async () => assertOk(await client.me.stats.get()),
  });
}
