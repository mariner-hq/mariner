import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { browseKeys, homeKeys, itemKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

export type MetadataDetail = components["schemas"]["MetadataDetailResponse"];

/** The raw provider metadata row plus every manual override for one item; pass `enabled = open` so a detail page that never opens the editor makes no request. */
export function useItemMetadata(itemId: string, enabled = true) {
  return useQuery({
    queryKey: itemKeys.metadata(itemId),
    queryFn: async () => assertOk(await client.metadata.items.metadata.get(itemId)),
    enabled: itemId.length > 0 && enabled,
  });
}

/** Apply a single field override and refresh the editor, the item detail, and any listing whose title or year it changes. */
export function useApplyOverride(itemId: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (input: { fieldName: string; value: string }) => {
      const result = await client.metadata.items.metadata.put(itemId, {
        field_name: input.fieldName,
        value: input.value,
      });
      if (result.error) throw result.error;
    },
    onSuccess: (_data, input) => invalidateOverrideQueries(queryClient, itemId, input.fieldName),
  });
}

/** Revert a field to its provider value; idempotent server-side. */
export function useClearOverride(itemId: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (fieldName: string) => {
      const result = await client.metadata.items.metadata.delete(itemId, {
        field_name: fieldName,
      });
      if (result.error) throw result.error;
    },
    onSuccess: (_data, fieldName) => invalidateOverrideQueries(queryClient, itemId, fieldName),
  });
}

function invalidateOverrideQueries(
  queryClient: ReturnType<typeof useQueryClient>,
  itemId: string,
  fieldName: string,
) {
  void queryClient.invalidateQueries({ queryKey: itemKeys.metadata(itemId) });
  // The detail key is the prefix of technical-info/images/subtitles — exact keeps one edit from refetching them all.
  void queryClient.invalidateQueries({ queryKey: itemKeys.detail(itemId), exact: true });
  // Only title/year affect listings; a rescue also changes the home rails.
  if (fieldName === "title" || fieldName === "year") {
    void queryClient.invalidateQueries({ queryKey: browseKeys.all });
    void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
    void queryClient.invalidateQueries({ queryKey: itemKeys.continueWatching });
  }
}
