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
  if (key === "playback.save_percent" || key === "playback.completion_percent") refreshPlayback(queryClient);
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

type Edit = { value: unknown } | { reset: true };

/** Serialize saves and resets of the same key across profile and player.
 * Start the optimistic update inside the scope, after any earlier write. */
export function usePreferenceEdit(key: string) {
  const queryClient = useQueryClient();
  const preferences = profileKeys.preferences;
  return useMutation<PreferenceAppliedResponse, ApiErrorBody, Edit>({
    scope: { id: profileKeys.preferenceEdit(key) },
    mutationFn: async (edit) => {
      await queryClient.cancelQueries({ queryKey: profileKeys.preferences });
      if ("reset" in edit) return assertOk(await client.me.preferences.deleteById.delete(key));
      const previous = queryClient.getQueryData<Preference[]>(preferences)?.find(p => p.key === key);
      queryClient.setQueryData<Preference[]>(preferences, (old) =>
        old?.map((pref) =>
          pref.key === key ? { ...pref, value: edit.value, source: "profile" } : pref,
        ),
      );
      try {
        return assertOk(await client.me.preferences.update.put(key, edit));
      } catch (error) {
        if (previous) {
          queryClient.setQueryData<Preference[]>(preferences, (old) =>
            old?.map(pref => pref.key === key ? previous : pref),
          );
        }
        throw error;
      }
    },
    // The PUT response is authoritative — write it into the cache instead of a
    // redundant invalidation GET.
    onSuccess: (applied) => {
      queryClient.setQueryData<Preference[]>(preferences, (old) =>
        old?.map((pref) =>
          pref.key === applied.key
            ? { ...pref, value: applied.value, source: applied.source }
            : pref,
        ),
      );
      refreshPreferenceQueries(queryClient, applied.key);
    },
  });
}
