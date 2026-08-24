import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk, type ApiErrorBody } from "@/lib/api";
import { client } from "@/lib/client";
import { shareTokenKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type ShareTokenResponse = components["schemas"]["ShareTokenResponse"];
type CreateShareTokenRequest = components["schemas"]["CreateShareTokenRequest"];

/** The admin's share tokens, newest first — `GET /api/v1/share-tokens`
 *  (admin only). Includes revoked and expired tokens so outstanding share
 *  links stay visible. */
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

/** Hard-delete a share token — removes the row entirely (revocation keeps it
 *  with `revoked_at` set; purge forgets the link ever existed). */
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

/** Title-sorted items of one library for the create-share item picker —
 *  `GET /api/v1/libraries/{id}/items?sort=title&limit=100` (limit 100 is the
 *  v1 cap for the picker; the grid paginates with its own limits). The picker
 *  only shares playable media items — never a whole show — so the tagged
 *  entries are unwrapped to their playable `ItemResponse`. Lives on its own
 *  `shareTokenKeys.items` root — the picker stores a bare `ItemResponse[]`
 *  while the grid's `libraryKeys.items` entries hold a paginated page, so
 *  sharing a key prefix would corrupt both caches. */
export function useLibraryShareItems(libraryId: string) {
  return useQuery<components["schemas"]["ItemResponse"][]>({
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
