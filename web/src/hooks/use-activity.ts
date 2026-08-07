import { useCallback } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useQueryCacheData } from "@/hooks/use-query-cache";
import { mockActivity, mockPresence, type ActivityEntry } from "@/lib/mock";
import { activityKeys } from "@/lib/query-keys";

export type { ActivityEntry, PresenceEntry } from "@/lib/mock";

/** Activity feed entries (SSE cache-patching lands at the API swap). */
export function useActivityFeed() {
  return useQuery({
    queryKey: activityKeys.feed,
    queryFn: async () => mockActivity,
    initialData: mockActivity,
  });
}

/** Who's watching now (home presence strip + shell). */
export function usePresence() {
  return useQuery({
    queryKey: activityKeys.presence,
    queryFn: async () => mockPresence,
    initialData: mockPresence,
  });
}

/**
 * Feed + "mark all read" with one source of truth. The read state lives in
 * the query cache (optimistic setQueryData), so the bell dropdown and the
 * activity page can never diverge — marking read in one is visible in the
 * other. `useQueryCacheData` (not useQuery) reads the cache because the
 * observer doesn't re-render on direct cache writes in this stack.
 */
export function useActivityEntries() {
  const queryClient = useQueryClient();
  const { data: feed } = useActivityFeed();
  const cached = useQueryCacheData<ActivityEntry[]>(activityKeys.feed);
  const entries = cached ?? feed;

  const markAllRead = useCallback(() => {
    queryClient.setQueryData<ActivityEntry[]>(activityKeys.feed, (current) =>
      (current ?? []).map((entry) => (entry.unread ? { ...entry, unread: false } : entry)),
    );
  }, [queryClient]);

  return { entries, markAllRead };
}
