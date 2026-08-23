import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { healthKeys, libraryKeys } from "@/lib/query-keys";
import { useRemoveItem } from "@/hooks/use-remove-item";

/** The aggregate media health report (missing items, needs-review items,
 *  missing-metadata buckets, per-library pipeline status) — the admin Health
 *  page's data surface. */
export function useHealth() {
  return useQuery({
    queryKey: healthKeys.all,
    queryFn: async () => assertOk(await client.admin.health.get()),
  });
}

/** Remove a missing item from the library — DB rows and server-owned caches
 *  only; the media file stays on disk and a rescan re-imports it. Refetches
 *  the health report, the library counters, and the removed item's detail. */
export function useRemoveHealthItem() {
  return useRemoveItem(healthKeys.all);
}

/** The configured match-provider names — the manual-resolve modal's picker. */
export function useMetadataProviders() {
  return useQuery({
    queryKey: healthKeys.providers,
    queryFn: async () => assertOk(await client.admin.metadata.providers.get()).names,
  });
}

/** Enrich a TV show (and its seasons + missing episodes) through the
 *  background enrichment pool — the health page's per-show action. Refetches
 *  the health report and the library counters once the run completes.
 *  Expects `202 Accepted`; the actual enrichment runs asynchronously. */
export function useEnrichShow() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (showId: string) => {
      const result = await client.shows.enrich.post(showId);
      if (result.error) throw result.error;
    },
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: healthKeys.all });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
    },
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
