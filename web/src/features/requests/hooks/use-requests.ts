import {
  keepPreviousData,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { assertOk, type ApiErrorBody } from "@/lib/api";
import { client } from "@/lib/client";
import { requestKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";
import type { RequestMediaTypeFilter } from "@/lib/constants";

export type MediaRequestCandidate = components["schemas"]["MediaRequestCandidateResponse"];
export type MediaRequest = components["schemas"]["MediaRequestResponse"];
export type MediaRequestList = components["schemas"]["MediaRequestListResponse"];

/** Page size for the user's own request list. */
export const REQUEST_PAGE_SIZE = 20;

/** Fixed page size for the Explore results — the gateway caps the upstream
 *  shortlist, so the page is sliced locally. */
export const EXPLORE_PAGE_SIZE = 12;

export type { RequestMediaTypeFilter } from "@/lib/constants";

/** Provider meta-search, run only for an explicitly submitted query. */
export function useRequestSearch(mediaType: RequestMediaTypeFilter, query: string) {
  const text = query.trim();
  return useQuery({
    queryKey: requestKeys.search(mediaType, text),
    queryFn: async () =>
      assertOk(
        await client.requests.search.get({
          query: text,
          ...(mediaType === "all" ? {} : { media_type: mediaType }),
        }),
      ),
    enabled: text.length >= 2,
    // A provider search costs paced upstream calls; keep the submitted query
    // cached instead of refetching on every focus/remount.
    staleTime: 5 * 60 * 1000,
    refetchOnWindowFocus: false,
  });
}

export function useMyRequests(page: number) {
  return useQuery<MediaRequestList>({
    queryKey: requestKeys.mine(page),
    queryFn: async () =>
      assertOk(
        await client.requests.list.get({
          page,
          per_page: REQUEST_PAGE_SIZE,
        }),
      ),
    placeholderData: keepPreviousData,
  });
}

export function useCreateRequest() {
  const queryClient = useQueryClient();
  return useMutation<
    MediaRequest,
    ApiErrorBody,
    components["schemas"]["CreateMediaRequestRequest"]
  >({
    mutationFn: async (body) => assertOk(await client.requests.list.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: requestKeys.mineAll });
    },
  });
}

export function useCreateManualRequest() {
  const queryClient = useQueryClient();
  return useMutation<
    MediaRequest,
    ApiErrorBody,
    components["schemas"]["CreateManualMediaRequestRequest"]
  >({
    mutationFn: async (body) => assertOk(await client.requests.manual.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: requestKeys.mineAll });
    },
  });
}

export function useWithdrawRequest() {
  const queryClient = useQueryClient();
  return useMutation<void, ApiErrorBody, string>({
    mutationFn: async (id) => {
      const result = await client.requests.deleteById.delete(id);
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: requestKeys.mineAll });
    },
  });
}
