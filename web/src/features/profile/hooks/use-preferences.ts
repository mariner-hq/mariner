import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk, type ApiErrorBody } from "@/lib/api";
import { client } from "@/lib/client";
import { itemKeys, profileKeys } from "@/lib/query-keys";
import type { QueryClient } from "@tanstack/react-query";
import { refreshPlayback } from "@/lib/playback-cache";
import type { Preference } from "@/features/profile/lib/preference-model";
import type { components } from "@/types/api";

type PreferenceAppliedResponse = components["schemas"]["PreferenceAppliedResponse"];

function refreshPreferenceQueries(queryClient: QueryClient, key: string) {
  if (key === "playback.save_percent") refreshPlayback(queryClient);
  if (key === "playback.preferred_audio_language") {
    queryClient.removeQueries({type: "inactive", predicate: ({queryKey}) => itemKeys.isTechnicalInfo(queryKey)});
    void queryClient.invalidateQueries({predicate: ({queryKey}) => itemKeys.isTechnicalInfo(queryKey)});
  }
}

/** Every registered preference with its effective value and source. */
export function usePreferences() {
  return useQuery({
    queryKey: profileKeys.preferences,
    queryFn: async () => assertOk(await client.me.preferences.get()).preferences,
  });
}

interface SetVariables {
  key: string;
  value: unknown;
}

/** Persist one preference with an optimistic cache write; a failed request
 *  rolls the snapshot back. */
export function useSetPreference() {
  const queryClient = useQueryClient();
  return useMutation<
    PreferenceAppliedResponse,
    ApiErrorBody,
    SetVariables,
    { previous: Preference[] | undefined }
  >({
    mutationFn: async ({ key, value }) =>
      assertOk(await client.me.preferences.update.put(key, { value })),
    onMutate: async ({ key, value }) => {
      await queryClient.cancelQueries({ queryKey: profileKeys.preferences });
      const previous = queryClient.getQueryData<Preference[]>(profileKeys.preferences);
      queryClient.setQueryData<Preference[]>(profileKeys.preferences, (old) =>
        old?.map((pref) =>
          pref.key === key ? { ...pref, value, source: "profile" } : pref,
        ),
      );
      return { previous };
    },
    onError: (_error, _variables, context) => {
      if (context?.previous !== undefined) {
        queryClient.setQueryData(profileKeys.preferences, context.previous);
      }
    },
    // The PUT response is authoritative — write it into the cache instead of a
    // redundant invalidation GET.
    onSuccess: (applied) => {
      refreshPreferenceQueries(queryClient, applied.key);
      queryClient.setQueryData<Preference[]>(profileKeys.preferences, (old) =>
        old?.map((pref) =>
          pref.key === applied.key
            ? { ...pref, value: applied.value, source: applied.source }
            : pref,
        ),
      );
    },
  });
}

/** Reset one preference to its registry default; the response value is written
 *  straight into the cache. */
export function useResetPreference() {
  const queryClient = useQueryClient();
  return useMutation<PreferenceAppliedResponse, ApiErrorBody, string>({
    mutationFn: async (key) => assertOk(await client.me.preferences.deleteById.delete(key)),
    onSuccess: (applied) => {
      refreshPreferenceQueries(queryClient, applied.key);
      queryClient.setQueryData<Preference[]>(profileKeys.preferences, (old) =>
        old?.map((pref) =>
          pref.key === applied.key
            ? { ...pref, value: applied.value, source: applied.source }
            : pref,
        ),
      );
    },
  });
}
