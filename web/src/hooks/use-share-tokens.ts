import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk, type ApiErrorBody } from "@/lib/api";
import { client } from "@/lib/client";
import { shareTokenKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type ShareTokenResponse = components["schemas"]["ShareTokenResponse"];
type CreateShareTokenRequest = components["schemas"]["CreateShareTokenRequest"];

/** The admin's share tokens, newest first (admin only), including revoked and
 *  expired ones so outstanding share links stay visible. */
export function useShareTokens() {
  return useQuery({
    queryKey: shareTokenKeys.all,
    queryFn: async () => assertOk(await client.share_tokens.list.get()),
  });
}

export function useCreateShareToken() {
  const queryClient = useQueryClient();
  return useMutation<ShareTokenResponse, ApiErrorBody, CreateShareTokenRequest>({
    mutationFn: async (body) => assertOk(await client.share_tokens.list.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: shareTokenKeys.all });
    },
  });
}

export function useRevokeShareToken() {
  const queryClient = useQueryClient();
  return useMutation<void, ApiErrorBody, string>({
    mutationFn: async (token) => {
      const result = await client.share_tokens.deleteById.delete(token);
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: shareTokenKeys.all });
    },
  });
}

/** Hard-delete a share token: the row is removed entirely (revoke keeps it with
 *  `revoked_at` set). */
export function useDeleteShareToken() {
  const queryClient = useQueryClient();
  return useMutation<void, ApiErrorBody, string>({
    mutationFn: async (token) => {
      const result = await client.share_tokens.purge.delete(token);
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: shareTokenKeys.all });
    },
  });
}

/** Title-sorted playable items of one library for the create-share picker (100 is
 *  the v1 cap). It sits on its own `shareTokenKeys.items` root: the picker stores a
 *  bare array while the grid's `libraryKeys.items` holds a paginated page, so a
 *  shared key prefix would corrupt both caches. */
export function useLibraryShareItems(libraryId: string) {
  return useQuery<components["schemas"]["ItemSummaryResponse"][]>({
    queryKey: shareTokenKeys.items(libraryId),
    queryFn: async () => {
      const page = assertOk(await client.libraries.items.get(libraryId, { sort: "title", limit: 100 }));
      return page.items
        .filter((entry) => entry.kind === "movie" || entry.kind === "music")
        .map((entry) => entry.item);
    },
    enabled: libraryId.length > 0,
  });
}
