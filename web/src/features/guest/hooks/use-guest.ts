import {
  keepPreviousData,
  useInfiniteQuery,
  useQuery,
  type UseInfiniteQueryResult,
  type UseQueryResult,
} from "@tanstack/react-query";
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
type SubtitleResponse = components["schemas"]["SubtitleResponse"];

/** Page size for the guest browse lists (the API caps at 100). */
const GUEST_PAGE_SIZE = 50;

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

/** A shared library's items, paged for "load more". `libraryId` selects which
 *  library a server-scoped token browses; `q` is an optional title search. */
export function useGuestLibraryItems(
  token: string,
  libraryId: string | null,
  q: string,
): UseInfiniteQueryResult<
  { pages: PaginatedLibraryItemsResponse[]; pageParams: number[] },
  unknown
> {
  return useInfiniteQuery({
    queryKey: guestKeys.libraryItems(token, libraryId ?? "", q),
    queryFn: async ({ pageParam }) => {
      const page = assertOk(
        await client.share.items.get(token, {
          offset: pageParam,
          limit: GUEST_PAGE_SIZE,
          ...(libraryId ? { library_id: libraryId } : {}),
          ...(q ? { q } : {}),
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
    initialPageParam: 0,
    getNextPageParam: (lastPage, allPages) => {
      const loaded = allPages.reduce((count, page) => count + page.items.length, 0);
      return loaded < lastPage.total ? loaded : undefined;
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
    queryFn: async () =>
      withGuestArt(token, assertOk(await client.share.items.getById.get(token, id))),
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

/** A season's episodes through a token, paged for "load more". */
export function useGuestSeasonItems(
  token: string,
  seasonId: string,
): UseInfiniteQueryResult<{ pages: PaginatedItemsResponse[]; pageParams: number[] }, unknown> {
  return useInfiniteQuery({
    queryKey: guestKeys.seasonItems(token, seasonId),
    queryFn: async ({ pageParam }) => {
      const page = assertOk(
        await client.share.seasons.items.get(token, seasonId, {
          offset: pageParam,
          limit: GUEST_PAGE_SIZE,
        }),
      );
      return { ...page, items: page.items.map((item) => withGuestArt(token, item)) };
    },
    initialPageParam: 0,
    getNextPageParam: (lastPage, allPages) => {
      const loaded = allPages.reduce((count, page) => count + page.items.length, 0);
      return loaded < lastPage.total ? loaded : undefined;
    },
    enabled: token.length > 0 && seasonId.length > 0,
    placeholderData: keepPreviousData,
  });
}

/** An item's subtitle tracks through a token. */
export function useGuestSubtitles(
  token: string,
  id: string,
): UseQueryResult<SubtitleResponse[], unknown> {
  return useQuery({
    queryKey: guestKeys.subtitles(token, id),
    queryFn: async () => assertOk(await client.share.items.subtitles.get(token, id)),
    enabled: token.length > 0 && id.length > 0,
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
