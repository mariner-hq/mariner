import { useCallback } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { eventLabel, type EventName } from "@/lib/events";
import { useQueryCacheData } from "@/hooks/use-query-cache";
import { useSseEvents } from "@/hooks/use-event-source";
import { type ActivityEntry, type ActivityKind } from "@/lib/mock";
import { activityKeys } from "@/lib/query-keys";
import { PAGE_SIZE } from "@/lib/list-page";
import type { components } from "@/types/api";

type ActivityFeedEntryDto = components["schemas"]["ActivityFeedEntryDto"];

export type { ActivityEntry } from "@/lib/mock";

/** Stable empty default so consumers always get a real array (they deref
 *  `.length` / `.slice` directly). */
const EMPTY_FEED: ActivityEntry[] = [];

/** Feed icon per backend event name (catalog mirrored in lib/events.ts); unmapped
 *  names fall back to `scan`, the neutral icon, so the lookup can never miss. */
const KIND_BY_EVENT: Partial<Record<EventName, ActivityKind>> = {
  "stream.started": "playback",
  "library.scanned": "scan",
  "scan.started": "scan",
  "scan.walk_progress": "scan",
  "scan.completed": "scan",
  "scan.cancelled": "scan",
  "item.metadata_updated": "enrich",
  "enrichment.progress": "enrich",
  "probe.batch_progress": "enrich",
  "trickplay.generated": "enrich",
  "trickplay.failed": "enrich",
  "trickplay.batch_progress": "enrich",
};

function activityKindFor(eventName: string): ActivityKind {
  return KIND_BY_EVENT[eventName as EventName] ?? "scan";
}

/** Map a persisted feed entry to the display row. `detail` and `unread` are
 *  omitted: payload extraction is event-specific and the server has no read
 *  tracking. */
function toActivityEntry(entry: ActivityFeedEntryDto): ActivityEntry {
  return {
    id: entry.id,
    kind: activityKindFor(entry.event_name),
    title: eventLabel(entry.event_name),
    time: entry.created_at,
  };
}

/** The persisted activity feed mapped to display entries; read state stays in the
 *  query cache, owned by `useActivityEntries`. */
export function useActivityFeed(page = 1) {
  return useQuery({
    queryKey: activityKeys.feed(page),
    queryFn: async () => {
      const feed = assertOk(
        await client.events.activity_feed.get({ page: page - 1, per_page: PAGE_SIZE }),
      );
      return { entries: feed.items.map(toActivityEntry), hasMore: page * PAGE_SIZE < feed.total };
    },
  });
}

/** Events that add or change a feed entry. The high-frequency progress ticks are
 *  deliberately excluded: the feed only records terminal/admin actions, and
 *  invalidating per tick would turn the page poll into a request storm. */
export const RECENT_ACTIVITY_EVENT_NAMES = [
  "library.scanned",
  "scan.completed",
  "scan.cancelled",
  "item.metadata_updated",
  "settings.updated",
  "session.revoked",
  "backup.created",
  "backup.restored",
  "scheduled_task.updated",
  "stream.started",
] as const satisfies readonly EventName[];

/** Root prefix of `activityKeys.recent(limit)`: one invalidation reaches whichever
 *  page size is mounted. */
const RECENT_ACTIVITY_ROOT = ["activity", "recent"] as const;

/**
 * The admin overview's "Recent activity": newest `limit` entries, keyed by limit so
 * page sizes are separate cache entries. Live-updates on the low-frequency feed
 * events and on SSE (re)connect; the 30 s poll is the fallback.
 */
export function useRecentActivity(limit = 5, options?: { refetchInterval?: number | false }) {
  const queryClient = useQueryClient();
  const invalidate = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: RECENT_ACTIVITY_ROOT });
  }, [queryClient]);
  useSseEvents(RECENT_ACTIVITY_EVENT_NAMES, invalidate, invalidate);
  return useQuery({
    queryKey: activityKeys.recent(limit),
    queryFn: async () => assertOk(await client.events.activity_feed.get({ per_page: limit })).items,
    ...options,
  });
}

/**
 * Feed + "mark all read" with the read state in the query cache, so the bell and
 * the activity page can never diverge (the server has no read tracking).
 * `useQueryCacheData` rather than `useQuery` because the observer doesn't
 * re-render on direct cache writes in this stack.
 */
export function useActivityEntries(page = 1) {
  const queryClient = useQueryClient();
  const { data: feed, isLoading, isError, refetch } = useActivityFeed(page);
  const cached = useQueryCacheData<typeof feed>(activityKeys.feed(page));
  const entries = cached?.entries ?? feed?.entries ?? EMPTY_FEED;

  const markAllRead = useCallback(() => {
    queryClient.setQueryData<typeof feed>(activityKeys.feed(page), (current) =>
      current && { ...current, entries: current.entries.map((entry) => (entry.unread ? { ...entry, unread: false } : entry)) },
    );
  }, [queryClient, page]);

  return { entries, markAllRead, isLoading, isError, refetch, hasMore: feed?.hasMore ?? false };
}
