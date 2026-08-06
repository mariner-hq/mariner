import { useQuery } from "@tanstack/react-query";
import { mockActivity, mockPresence } from "@/lib/mock";
import { activityKeys } from "@/lib/query-keys";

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
