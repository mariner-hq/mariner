import { useCallback } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { useSseEvents } from "@/hooks/use-event-source";
import { healthKeys } from "@/lib/query-keys";
import { useRemoveItem } from "@/hooks/use-remove-item";
import type { components } from "@/types/api";

/** Events that change the health report: a scan completing (missing items
 *  reappear/vanish) and a *terminal* enrichment tick (the run flipped each
 *  library to done). The per-tick `enrichment.progress` stream is filtered in
 *  the handler below — invalidating on every tick would turn the health report
 *  into a request storm. */
export const HEALTH_INVALIDATION_EVENT_NAMES = ["scan.completed", "enrichment.progress"] as const;

/** The aggregate media health report (missing items, needs-review items,
 *  missing-metadata buckets, per-library pipeline status) — the admin Health
 *  page's data surface.
 *
 * Live-updates on scan completion, on the terminal `enrichment.progress`
 * tick (`run_complete === true` only), and on every SSE (re)connect. */
export function useHealth() {
  const queryClient = useQueryClient();
  const invalidate = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: healthKeys.all });
  }, [queryClient]);
  useSseEvents(
    HEALTH_INVALIDATION_EVENT_NAMES,
    (payload) => {
      // Intermediate enrichment ticks (run_complete = false) are progress,
      // not state changes — only the run's final tick flips the report.
      if (payload.event === "enrichment.progress" && payload.run_complete !== true) return;
      invalidate();
    },
    invalidate,
  );
  return useQuery({
    queryKey: healthKeys.all,
    queryFn: async () => assertOk(await client.admin.health.get()),
  });
}

/** One page of the unified needs-review list — the health page's Movies / TV
 *  Shows columns. `type` selects the column (`movie` rows carry their bucket;
 *  `tv` rows are whole-show rollups with the extras badge). */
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

/** Remove a missing item from the library — DB rows and server-owned caches
 *  only; the media file stays on disk and a rescan re-imports it. Refetches
 *  the health report, the library counters, and the removed item's detail. */
export function useRemoveHealthItem() {
  return useRemoveItem(healthKeys.all);
}

/** The configured match providers + per-media-type defaults — the
 *  manual-resolve modal's picker. Returns the full response so the modal can
 *  preselect the default provider for the resolved item/show's media type. */
export function useMetadataProviders() {
  return useQuery({
    queryKey: healthKeys.providers,
    queryFn: async () =>
      assertOk(await client.admin.metadata.providers.get()),
  });
}

/** Search one named provider for an item — returns every candidate so the
 *  admin can pick (the health page's manual-resolve modal). */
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

/** Persist a provider entry (fetched by provider id) for an item — the
 *  manual-resolve confirm step. Refetches the health report so the resolved
 *  item leaves its bucket. */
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
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: healthKeys.all });
    },
  });
}

/** Search one named provider for a whole TV show — returns every candidate so
 *  the admin can pick (the health page's manual-resolve modal for a show). */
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

/** Persist a provider entry (fetched by provider id) for a whole TV show — the
 *  manual-resolve confirm step. Returns the remaining-gaps report (A3b) so the
 *  dialog can tell the admin what the show still needs. Refetches the health
 *  report so the resolved show leaves its bucket. */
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
