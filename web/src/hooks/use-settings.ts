import { useCallback } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { useSseEvents } from "@/hooks/use-event-source";
import { settingKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type SettingAppliedResponse = components["schemas"]["SettingAppliedResponse"];

/** Full settings snapshot — editable entries (with provenance) + read-only
 *  display values. Live-updates on `settings.updated` and on every SSE
 *  (re)connect, so a change from another tab is picked up without a refresh. */
export function useSettings() {
  const queryClient = useQueryClient();
  const invalidate = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: settingKeys.all });
  }, [queryClient]);
  useSseEvents(["settings.updated"], invalidate, invalidate);
  return useQuery({
    queryKey: settingKeys.all,
    queryFn: async () => assertOk(await client.settings.list.get()),
    // A provider config change rebuilds the gateway asynchronously; poll
    // briefly until the snapshot reports the rebuild finished.
    refetchInterval: (query) =>
      query.state.data?.provider_gateway_pending === true ? 500 : false,
  });
}

export function useUpdateSetting() {
  const queryClient = useQueryClient();
  return useMutation<SettingAppliedResponse, unknown, { key: string; value: unknown }>({
    mutationFn: async ({ key, value }) => assertOk(await client.settings.update.put(key, { value })),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: settingKeys.all });
    },
  });
}

/** Reset one setting to its file/env/default value. */
export function useResetSetting() {
  const queryClient = useQueryClient();
  return useMutation<SettingAppliedResponse, unknown, string>({
    mutationFn: async (key) => assertOk(await client.settings.deleteById.delete(key)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: settingKeys.all });
    },
  });
}
