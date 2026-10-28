import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk, type ApiErrorBody } from "@/lib/api";
import { client } from "@/lib/client";
import { requestKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

export type MediaRequestCandidate = components["schemas"]["MediaRequestCandidateResponse"];
export type MediaRequestPreview = components["schemas"]["MediaRequestPreviewResponse"];
export type MediaRequest = components["schemas"]["MediaRequestResponse"];
export type MediaRequestList = components["schemas"]["MediaRequestListResponse"];

/** Page size for the user's own request list. */
export const REQUEST_PAGE_SIZE = 20;

export interface RequestSelection {
  provider: string;
  providerId: string;
  mediaType: string;
}

/** Provider meta-search, run only for an explicitly submitted query. */
export function useRequestSearch(mediaType: string, query: string) {
  const text = query.trim();
  return useQuery({
    queryKey: requestKeys.search(mediaType, text),
    queryFn: async () =>
      assertOk(
        await client.requests.search.get({
          query: text,
          media_type: mediaType,
        }),
      ),
    enabled: text.length >= 2,
  });
}

/** Server-fetched provider snapshot for the selected candidate. */
export function useRequestPreview(selection: RequestSelection | null) {
  return useQuery({
    queryKey: requestKeys.preview(
      selection?.provider ?? "",
      selection?.providerId ?? "",
      selection?.mediaType ?? "",
    ),
    queryFn: async () =>
      assertOk(
        await client.requests.preview.get({
          provider: selection?.provider ?? "",
          provider_id: selection?.providerId ?? "",
          media_type: selection?.mediaType ?? "",
        }),
      ),
    enabled: selection !== null,
    // Provider metadata is stable for a dialog session; only the explicit
    // search/selection changes the candidate.
    staleTime: 5 * 60 * 1000,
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
      void queryClient.invalidateQueries({ queryKey: requestKeys.all });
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
      void queryClient.invalidateQueries({ queryKey: requestKeys.all });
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
      void queryClient.invalidateQueries({ queryKey: requestKeys.all });
    },
  });
}
