import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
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

/** Auth removes viewer queries on logout, expiry and account replacement.
 * The query instance survives refetches but never a session change, even
 * when the same account signs back in. Capture it before queuing the edit. */
export function usePreferenceOwner() {
  const cache = useQueryClient().getQueryCache();
  const owner = cache.find({ queryKey: profileKeys.preferences });
  return useCallback(() => Boolean(owner && cache.find({ queryKey: profileKeys.preferences }) === owner), [cache, owner]);
}

type PendingEdit = { edit: Edit; owns: () => boolean };

/** Serialize saves and resets of the same key across profile and player.
 * Start the optimistic update inside the scope, after any earlier write. */
export function usePreferenceEdit(key: string) {
  const queryClient = useQueryClient();
  const preferences = profileKeys.preferences;
  const owns = usePreferenceOwner();
  const mutation = useMutation<PreferenceAppliedResponse, ApiErrorBody, PendingEdit>({
    scope: { id: profileKeys.preferenceEdit(key) },
    mutationFn: async ({ edit, owns }) => {
      if (!owns()) throw new Error("Session changed");
      await queryClient.cancelQueries({ queryKey: profileKeys.preferences });
      if (!owns()) throw new Error("Session changed");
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
        if (previous && owns()) {
          queryClient.setQueryData<Preference[]>(preferences, (old) =>
            old?.map(pref => pref.key === key ? previous : pref),
          );
        }
        throw error;
      }
    },
    // The PUT response is authoritative — write it into the cache instead of a
    // redundant invalidation GET.
    onSuccess: (applied, { owns }) => {
      if (!owns()) return;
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
  const submit = mutation.mutate;
  const mutate = useCallback((edit: Edit, options?: { onSuccess: () => void }) => {
    submit({ edit, owns }, { onSuccess: () => { if (owns()) options?.onSuccess(); } });
  }, [submit, owns]);
  return { mutate, isPending: mutation.isPending, isError: mutation.isError, isSuccess: mutation.isSuccess };
}
