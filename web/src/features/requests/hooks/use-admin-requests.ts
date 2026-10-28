import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk, type ApiErrorBody } from "@/lib/api";
import { client } from "@/lib/client";
import { requestKeys } from "@/lib/query-keys";
import { useSseEvents } from "@/hooks/use-event-source";
import type { components } from "@/types/api";
import type { RequestAction, RequestStatus } from "@/features/requests/lib/request-utils";

export type AdminMediaRequest = components["schemas"]["AdminMediaRequestResponse"];
export type AdminMediaRequestList = components["schemas"]["AdminMediaRequestListResponse"];

/** Page size for the admin inbox. */
export const ADMIN_REQUEST_PAGE_SIZE = 20;

/** Admin inbox, filtered by the URL tab. */
export function useAdminRequests(filter: RequestStatus | "all", page: number) {
  return useQuery<AdminMediaRequestList>({
    queryKey: requestKeys.admin(filter, page),
    queryFn: async () =>
      assertOk(
        await client.requests.admin.list.get({
          status: filter,
          page,
          per_page: ADMIN_REQUEST_PAGE_SIZE,
        }),
      ),
  });
}

/** The pending count for the admin rail badge. The list response already
 *  carries `pending_count`, so this is one tiny page request instead of a
 *  second endpoint. */
export function usePendingRequestCount(enabled = true) {
  return useQuery<number>({
    queryKey: requestKeys.pendingCount,
    queryFn: async () => {
      const page = assertOk(
        await client.requests.admin.list.get({
          status: "pending",
          page: 0,
          per_page: 1,
        }),
      );
      return page.pending_count;
    },
    enabled,
    staleTime: 30 * 1000,
  });
}

export function useResolveRequest() {
  const queryClient = useQueryClient();
  return useMutation<
    components["schemas"]["MediaRequestResponse"],
    ApiErrorBody,
    { id: string; action: RequestAction }
  >({
    mutationFn: async ({ id, action }) =>
      assertOk(await client.requests.admin.resolve.post(id, { action })),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: requestKeys.all });
    },
  });
}

/** Invalidate the two request inboxes when the server publishes a request
 *  fact. Mounted once in the app shell. Deliberately does NOT invalidate the
 *  provider search/preview keys — a request event must never trigger another
 *  upstream provider call. */
export function useRequestEventsSync(): void {
  const queryClient = useQueryClient();
  useSseEvents(
    ["media_request.created", "media_request.resolved", "media_request.withdrawn"],
    () => {
      void queryClient.invalidateQueries({ queryKey: requestKeys.mineAll });
      void queryClient.invalidateQueries({ queryKey: requestKeys.adminAll });
    },
  );
}
