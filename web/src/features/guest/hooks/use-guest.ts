import { keepPreviousData, useQuery, type UseQueryResult } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { guestKeys } from "@/lib/query-keys";
import { withGuestArt } from "@/features/guest/lib/guest-art";
import type { components } from "@/types/api";

type GuestShareResponse = components["schemas"]["GuestShareResponse"];
type PaginatedLibraryItemsResponse = components["schemas"]["PaginatedLibraryItemsResponse"];
type PaginatedItemsResponse = components["schemas"]["PaginatedItemsResponse"];
type ItemResponse = components["schemas"]["ItemResponse"];
type ShowDetailResponse = components["schemas"]["ShowDetailResponse"];
type TechnicalInfoResponse = components["schemas"]["TechnicalInfoResponse"];
type HlsSessionResponse = components["schemas"]["HlsSessionResponse"];

/** Per-tab identity for the same-client session replacement, mirroring the
 *  authenticated player. Guest tabs share the module's session id key. */
function clientSessionId(): string {
  const key = "mariner.guest.client_session_id";
  try {
    const existing = window.sessionStorage.getItem(key);
    if (existing) return existing;
    const generated = crypto.randomUUID();
    window.sessionStorage.setItem(key, generated);
    return generated;
  } catch {
    // Private mode / blocked storage — a per-call id still lets the server
    // replace sessions; it just loses the same-tab dedup.
    return crypto.randomUUID();
  }
}

/** Resolve a share token's scope: the shared library, item, or the full
 *  server. The page branches on `scope_type`. */
export function useGuestScope(token: string): UseQueryResult<GuestShareResponse, unknown> {
  return useQuery({
    queryKey: guestKeys.scope(token),
    queryFn: async () => {
      const scope = assertOk(await client.share.getById.get(token));
      // Item art is session-gated too — rewrite it onto the guest route.
      return scope.item ? { ...scope, item: withGuestArt(token, scope.item) } : scope;
    },
    enabled: token.length > 0,
    retry: false,
  });
}

/** A page of a shared library's items. `libraryId` selects which library a
 *  server-scoped token browses; pass `null` for library tokens. */
export function useGuestLibraryItems(
  token: string,
  libraryId: string | null,
  offset: number,
  limit: number,
): UseQueryResult<PaginatedLibraryItemsResponse, unknown> {
  return useQuery({
    queryKey: guestKeys.libraryItems(token, libraryId ?? "", offset, limit),
    queryFn: async () => {
      const page = assertOk(
        await client.share.items.get(token, {
          offset,
          limit,
          ...(libraryId ? { library_id: libraryId } : {}),
        }),
      );
      return {
        ...page,
        items: page.items.map((entry) =>
          entry.kind === "tv"
            ? { ...entry, show: withGuestArt(token, entry.show) }
            : { ...entry, item: withGuestArt(token, entry.item) },
        ),
      };
    },
    enabled: token.length > 0,
    placeholderData: keepPreviousData,
  });
}

/** One item's detail through a token. */
export function useGuestItem(
  token: string,
  id: string,
): UseQueryResult<ItemResponse, unknown> {
  return useQuery({
    queryKey: guestKeys.item(token, id),
    queryFn: async () => withGuestArt(token, assertOk(await client.share.items.getById.get(token, id))),
    enabled: token.length > 0 && id.length > 0,
  });
}

/** One show with its seasons through a token. */
export function useGuestShow(
  token: string,
  id: string,
): UseQueryResult<ShowDetailResponse, unknown> {
  return useQuery({
    queryKey: guestKeys.show(token, id),
    queryFn: async () => {
      const detail = assertOk(await client.share.shows.getById.get(token, id));
      return {
        ...detail,
        show: withGuestArt(token, detail.show),
        seasons: detail.seasons.map((season) => withGuestArt(token, season)),
      };
    },
    enabled: token.length > 0 && id.length > 0,
  });
}

/** A page of a season's episodes through a token. */
export function useGuestSeasonItems(
  token: string,
  seasonId: string,
  offset: number,
  limit: number,
): UseQueryResult<PaginatedItemsResponse, unknown> {
  return useQuery({
    queryKey: guestKeys.seasonItems(token, seasonId, offset, limit),
    queryFn: async () => {
      const page = assertOk(
        await client.share.seasons.items.get(token, seasonId, { offset, limit }),
      );
      return { ...page, items: page.items.map((item) => withGuestArt(token, item)) };
    },
    enabled: token.length > 0 && seasonId.length > 0,
    placeholderData: keepPreviousData,
  });
}

/** Cached probe data for a guest item (empty shape when unprobed). */
export function useGuestTechnicalInfo(
  token: string,
  id: string,
): UseQueryResult<TechnicalInfoResponse, unknown> {
  return useQuery({
    queryKey: guestKeys.technicalInfo(token, id),
    queryFn: async () => assertOk(await client.share.items.technical_info.get(token, id)),
    enabled: token.length > 0 && id.length > 0,
  });
}

/** Mint a guest HLS session for an item. `startSeconds` is the requested
 *  anchor; the caller passes `null` until the anchor is known. */
export function useGuestHls(
  token: string,
  id: string,
  startSeconds: number | null,
): UseQueryResult<HlsSessionResponse, unknown> {
  return useQuery({
    queryKey: guestKeys.hls(token, id, startSeconds ?? 0),
    queryFn: async () =>
      assertOk(
        await client.share.items.hls.get(token, id, {
          start_seconds: startSeconds ?? 0,
          client_session_id: clientSessionId(),
        }),
      ),
    enabled: token.length > 0 && id.length > 0 && startSeconds !== null,
    staleTime: 0,
    retry: false,
  });
}
