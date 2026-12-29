import { useCallback } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { useSseEvents } from "@/hooks/use-event-source";
import { browseKeys, healthKeys, homeKeys, itemKeys } from "@/lib/query-keys";
import { useRemoveItem } from "@/hooks/use-remove-item";
import type { components } from "@/types/api";

/** Events that change the health report. Per-tick `enrichment.progress` is
 *  filtered in the handler — invalidating on every tick would storm the report. */
export const HEALTH_INVALIDATION_EVENT_NAMES = [
  "scan.completed",
  "scan.cancelled",
  "enrichment.progress",
] as const;

/** Live-updates on scan completion, on the terminal `enrichment.progress` tick
 *  (`run_complete === true` only), and on every SSE (re)connect. */
export function useHealth() {
  const queryClient = useQueryClient();
  const invalidate = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: healthKeys.all });
  }, [queryClient]);
  useSseEvents(
    HEALTH_INVALIDATION_EVENT_NAMES,
    (payload) => {
      // Intermediate ticks are progress, not state; only the final tick flips it.
      if (payload.event === "enrichment.progress" && payload.run_complete !== true) return;
      invalidate();
    },
    invalidate,
  );
  // Admin/bulk enrichment runs on the durable queue, so its completion is a
  // `job.updated` event rather than an enrichment-pool progress tick.
  useSseEvents(
    ["job.updated"],
    (payload) => {
      if (payload.kind !== "enrich") return;
      if (
        payload.status === "succeeded" ||
        payload.status === "failed" ||
        payload.status === "cancelled"
      ) {
        invalidate();
      }
    },
    invalidate,
  );
  return useQuery({
    queryKey: healthKeys.all,
    queryFn: async () => assertOk(await client.admin.health.get()),
  });
}

/** One page of the needs-review list for one column; `tv` rows are whole-show rollups. */
export function useNeedsReviewPage(type: "movie" | "tv", page: number) {
  return useQuery({
    queryKey: healthKeys.needsReview(type, page),
    queryFn: async () =>
      assertOk(
        await client.admin.needs_review.get({
          type,
          page,
          limit: 25,
        }),
      ),
    placeholderData: (prev) => prev,
  });
}

/** Removes DB rows and caches only — the file stays on disk and a rescan re-imports it. Refetches health and the item's detail. */
export function useRemoveHealthItem() {
  return useRemoveItem(healthKeys.all);
}

/** Configured match providers plus per-type defaults; the full response lets the modal preselect for the item's media type. */
export function useMetadataProviders() {
  return useQuery({
    queryKey: healthKeys.providers,
    queryFn: async () =>
      assertOk(await client.admin.metadata.providers.get()),
  });
}

/** Returns every candidate so the admin can pick. */
export function useSearchProvider() {
  return useMutation({
    mutationFn: async ({
      itemId,
      provider,
      query,
    }: {
      itemId: string;
      provider: string;
      query: string;
    }) =>
      assertOk(
        await client.admin.metadata.search.post(itemId, {
          provider,
          query,
        }),
      ),
  });
}

/** Persists a fetched provider entry for an item; refetching health lets it leave its bucket. */
export function useApplyProviderMetadata() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({
      itemId,
      provider,
      providerId,
    }: {
      itemId: string;
      provider: string;
      providerId: string;
    }) => {
      const result = await client.admin.metadata.apply.post(itemId, { provider, provider_id: providerId });
      if (result.error) throw result.error;
    },
    // The dialog may unmount during the request. A changed movie can also
    // appear in any other movie's related rail, including inactive queries.
    onSuccess: (_, { itemId }) => {
      for (const queryKey of [
        healthKeys.all, itemKeys.detail(itemId), itemKeys.searchAll, homeKeys.feed, browseKeys.all,
      ]) {
        void queryClient.invalidateQueries({ queryKey });
      }
    },
  });
}

/** Show variant of the manual-resolve search; every candidate so the admin can pick. */
export function useSearchShowProvider() {
  return useMutation({
    mutationFn: async ({
      showId,
      provider,
      query,
    }: {
      showId: string;
      provider: string;
      query: string;
    }) =>
      assertOk(
        await client.admin.shows.metadata.search.post(showId, {
          provider,
          query,
        }),
      ),
  });
}

/** Persists a provider entry for a whole show and returns the remaining-gaps report. */
export function useApplyShowMetadata() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({
      showId,
      provider,
      providerId,
    }: {
      showId: string;
      provider: string;
      providerId: string;
    }): Promise<components["schemas"]["ApplyShowMetadataResponse"] | undefined> => {
      const result = await client.admin.shows.metadata.apply.post(showId, {
        provider,
        provider_id: providerId,
      });
      if (result.error) throw result.error;
      return result.data;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: healthKeys.all });
    },
  });
}
