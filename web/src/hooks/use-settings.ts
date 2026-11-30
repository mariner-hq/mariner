import { useCallback } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { useSseEvents } from "@/hooks/use-event-source";
import { settingKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type SettingAppliedResponse = components["schemas"]["SettingAppliedResponse"];

/** Full settings snapshot — editable entries (with provenance) + read-only
 *  display values (admin Settings page).
 *
 * Live-updates on the server's `settings.updated` event (admin audience) and
 * on every SSE (re)connect, so a change made in another tab — or by the API
 * directly — re-reads the snapshot without a manual refresh. */
export function useSettings() {
  const queryClient = useQueryClient();
  const invalidate = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: settingKeys.all });
  }, [queryClient]);
  useSseEvents(["settings.updated"], invalidate, invalidate);
  return useQuery({
    queryKey: settingKeys.all,
    queryFn: async () => assertOk(await client.settings.list.get()),
  });
}

/** Apply one setting value (`PUT /api/v1/settings/{key}`). */
export function useUpdateSetting() {
  const queryClient = useQueryClient();
  return useMutation<SettingAppliedResponse, unknown, { key: string; value: unknown }>({
    mutationFn: async ({ key, value }) => assertOk(await client.settings.update.put(key, { value })),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: settingKeys.all });
    },
  });
}

/** Reset one setting to its file/env/default value (`DELETE /api/v1/settings/{key}`). */
export function useResetSetting() {
  const queryClient = useQueryClient();
  return useMutation<SettingAppliedResponse, unknown, string>({
    mutationFn: async (key) => assertOk(await client.settings.deleteById.delete(key)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: settingKeys.all });
    },
  });
}
