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
import { clientSessionId } from "@/features/player/lib/client-session";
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

const GUEST_PAGE_SIZE = 50;

/** Guest data is stable for a viewing session; the default refetch-on-focus
 *  would re-run every loaded page and, for HLS, mint a new transcode. */
const GUEST_QUERY_OPTIONS = { refetchOnWindowFocus: false } as const;

export function useGuestScope(token: string): UseQueryResult<GuestShareResponse, unknown> {
  return useQuery({
    queryKey: guestKeys.scope(token),
    queryFn: async () => {
      const scope = assertOk(await client.share.getById.get(token));
      // Item art is session-gated too — rewrite it onto the guest route.
      return scope.item ? { ...scope, item: withGuestArt(token, scope.item) } : scope;
    },
    ...GUEST_QUERY_OPTIONS,
    enabled: token.length > 0,
    retry: false,
  });
}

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
    ...GUEST_QUERY_OPTIONS,
    enabled: token.length > 0,
    placeholderData: keepPreviousData,
  });
}

export function useGuestItem(
  token: string,
  id: string,
): UseQueryResult<ItemResponse, unknown> {
  return useQuery({
    queryKey: guestKeys.item(token, id),
    queryFn: async () =>
      withGuestArt(token, assertOk(await client.share.items.getById.get(token, id))),
    ...GUEST_QUERY_OPTIONS,
    enabled: token.length > 0 && id.length > 0,
  });
}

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
    ...GUEST_QUERY_OPTIONS,
    enabled: token.length > 0 && id.length > 0,
  });
}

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
    ...GUEST_QUERY_OPTIONS,
    enabled: token.length > 0 && seasonId.length > 0,
    placeholderData: keepPreviousData,
  });
}

export function useGuestSubtitles(
  token: string,
  id: string,
): UseQueryResult<SubtitleResponse[], unknown> {
  return useQuery({
    queryKey: guestKeys.subtitles(token, id),
    queryFn: async () => assertOk(await client.share.items.subtitles.get(token, id)),
    ...GUEST_QUERY_OPTIONS,
    enabled: token.length > 0 && id.length > 0,
  });
}

/** Cached probe data; empty shape when unprobed. */
export function useGuestTechnicalInfo(
  token: string,
  id: string,
): UseQueryResult<TechnicalInfoResponse, unknown> {
  return useQuery({
    queryKey: guestKeys.technicalInfo(token, id),
    queryFn: async () => assertOk(await client.share.items.technical_info.get(token, id)),
    ...GUEST_QUERY_OPTIONS,
    enabled: token.length > 0 && id.length > 0,
  });
}

/** Mint a guest HLS session; the query stays disabled until the caller knows the
 *  `startSeconds` anchor. */
export function useGuestHls(
  token: string,
  id: string,
  startSeconds: number | null,
  /** Embedded bitmap subtitle track burned into this session, if any. */
  subtitleTrackId: string | null = null,
): UseQueryResult<HlsSessionResponse, unknown> {
  return useQuery({
    queryKey: guestKeys.hls(token, id, startSeconds ?? 0, subtitleTrackId),
    queryFn: async () =>
      assertOk(
        await client.share.items.hls.get(token, id, {
          start_seconds: startSeconds ?? 0,
          client_session_id: clientSessionId(),
          ...(subtitleTrackId ? { subtitle_track_id: subtitleTrackId } : {}),
        }),
      ),
    ...GUEST_QUERY_OPTIONS,
    enabled: token.length > 0 && id.length > 0 && startSeconds !== null,
    staleTime: 0,
    retry: false,
  });
}
