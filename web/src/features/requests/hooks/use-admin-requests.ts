import {
  keepPreviousData,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { assertOk, type ApiErrorBody } from "@/lib/api";
import { client } from "@/lib/client";
import { requestKeys } from "@/lib/query-keys";
import { useSseEvents } from "@/hooks/use-event-source";
import { useCurrentUser } from "@/hooks/use-auth";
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
    placeholderData: keepPreviousData,
  });
}

/** The pending count for the admin rail badge — one covering-index count,
 *  never the full inbox list. The layout/page that owns the nav passes the
 *  number down; presentational nav components never fetch. */
export function usePendingRequestCount(enabled = true) {
  return useQuery<number>({
    queryKey: requestKeys.pendingCount,
    queryFn: async () => {
      const body = assertOk(await client.requests.admin.pending_count.get());
      return body.pending_count;
    },
    enabled,
    staleTime: 60 * 1000,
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
      // The requester's list and both admin pages changed; the provider search
      // did not, and must never be refetched by a request mutation.
      void queryClient.invalidateQueries({ queryKey: requestKeys.mineAll });
      void queryClient.invalidateQueries({ queryKey: requestKeys.adminAll });
    },
  });
}

/** Invalidate the two request inboxes when the server publishes a request
 *  fact. Mounted once in the app shell. Deliberately does NOT invalidate the
 *  provider search/preview keys — a request event must never trigger another
 *  upstream provider call. */
export function useRequestEventsSync(): void {
  const queryClient = useQueryClient();
  const { data: user } = useCurrentUser();
  const userId = user?.id;
  const isAdmin = user?.is_admin ?? false;
  useSseEvents(
    ["media_request.created", "media_request.resolved", "media_request.withdrawn"],
    (payload) => {
      // The stream is global; only the requester's own inbox changed. Unknown
      // payload owners stay conservative (refresh), matching the old behavior.
      const owner = typeof payload.user_id === "string" ? payload.user_id : null;
      if (owner == null || userId == null || owner === userId) {
        void queryClient.invalidateQueries({ queryKey: requestKeys.mineAll });
      }
      // The admin inbox and badge see every request.
      if (isAdmin) {
        void queryClient.invalidateQueries({ queryKey: requestKeys.adminAll });
      }
    },
  );
}
