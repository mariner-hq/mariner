import { useCallback } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { eventLabel, type EventName } from "@/lib/events";
import { useQueryCacheData } from "@/hooks/use-query-cache";
import { mockPresence, type ActivityEntry, type ActivityKind } from "@/lib/mock";
import { activityKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type ActivityFeedEntryDto = components["schemas"]["ActivityFeedEntryDto"];

export type { ActivityEntry, PresenceEntry } from "@/lib/mock";

/** Page size for the feed request — the endpoint's documented default (the
 *  bell renders the newest three; the activity page renders the rest). */
const ACTIVITY_FEED_PAGE_SIZE = 50;

/** Stable empty default so `useActivityEntries` always hands pages a real
 *  array (the bell/activity page dereference `.length` / `.slice` directly). */
const EMPTY_FEED: ActivityEntry[] = [];

/** Feed icon category per backend event name. The catalog is mirrored in
 *  lib/events.ts (from `crates/core/src/events.rs`); names without a natural
 *  category — and any future name not yet in the catalog — fall back to
 *  `scan`, the most neutral "system activity" icon, so entries can never hit
 *  the icon lookup with an unknown kind. */
const KIND_BY_EVENT: Partial<Record<EventName, ActivityKind>> = {
  "stream.started": "playback",
  "library.scanned": "scan",
  "scan.started": "scan",
  "scan.walk_progress": "scan",
  "scan.completed": "scan",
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

/** Map a persisted feed entry to the display row the bell/feed page render.
 *  `title` is the event's human-readable label and `time` its `created_at` —
 *  the fields the server actually carries. `detail` is omitted (payload
 *  extraction is event-specific and undocumented) and `unread` is omitted
 *  (the server has no read tracking; read state is a client-cache concern). */
function toActivityEntry(entry: ActivityFeedEntryDto): ActivityEntry {
  return {
    id: entry.id,
    kind: activityKindFor(entry.event_name),
    title: eventLabel(entry.event_name),
    time: entry.created_at,
  };
}

/** The persisted activity feed (`GET /api/v1/activity-feed`), mapped to the
 *  display entries the bell and activity page render. Read-state stays in the
 *  query cache — `useActivityEntries` owns it and "mark all read". */
export function useActivityFeed() {
  return useQuery({
    queryKey: activityKeys.feed,
    queryFn: async () => {
      const feed = assertOk(
        await client.events.activity_feed.get({ per_page: ACTIVITY_FEED_PAGE_SIZE }),
      );
      return feed.items.map(toActivityEntry);
    },
  });
}

/** Who's watching now (home presence strip + shell). No presence endpoint
 *  exists yet — MAR-058 is the planned backend surface — so the typed
 *  fixture stays until then. */
export function usePresence() {
  return useQuery({
    queryKey: activityKeys.presence,
    queryFn: async () => mockPresence,
    initialData: mockPresence,
  });
}

/**
 * The admin overview's "Recent activity" — the newest `limit` entries from
 * the activity-feed endpoint, shown as event name + time. Keyed by limit on
 * its own `activityKeys.recent` root, so different page sizes are separate
 * cache entries and never share one payload.
 */
export function useRecentActivity(limit = 5, options?: { refetchInterval?: number | false }) {
  return useQuery({
    queryKey: activityKeys.recent(limit),
    queryFn: async () => assertOk(await client.events.activity_feed.get({ per_page: limit })).items,
    ...options,
  });
}

/**
 * Feed + "mark all read" with one source of truth. The read state lives in
 * the query cache (optimistic setQueryData), so the bell dropdown and the
 * activity page can never diverge — marking read in one is visible in the
 * other. The server has no read tracking, so entries arrive unread-free;
 * `markAllRead` is the client-cache contract the planned per-profile read
 * state (MAR-058) will slot into. `useQueryCacheData` (not useQuery) reads
 * the cache because the observer doesn't re-render on direct cache writes in
 * this stack.
 */
export function useActivityEntries() {
  const queryClient = useQueryClient();
  const { data: feed } = useActivityFeed();
  const cached = useQueryCacheData<ActivityEntry[]>(activityKeys.feed);
  const entries = cached ?? feed ?? EMPTY_FEED;

  const markAllRead = useCallback(() => {
    queryClient.setQueryData<ActivityEntry[]>(activityKeys.feed, (current) =>
      (current ?? []).map((entry) => (entry.unread ? { ...entry, unread: false } : entry)),
    );
  }, [queryClient]);

  return { entries, markAllRead };
}
