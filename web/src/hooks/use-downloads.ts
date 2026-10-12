import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { BROWSER_DEVICE_ID } from "@/lib/constants";
import { downloadKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

export type DownloadResponse = components["schemas"]["DownloadResponse"];
export type DownloadTier = components["schemas"]["DownloadTierResponse"];

/** A download row shaped for the manager page (map at the hook boundary). */
export interface DownloadRow {
  id: string;
  title: string;
  quality: string;
  sizeBytes: number;
  expiresAt: number;
  subtitleTrackId: string | null;
}

function toDownloadRow(download: DownloadResponse): DownloadRow {
  return {
    id: download.id,
    title: download.title,
    // A download always has a tier; fall back to the historical default.
    quality: download.tier_name ?? "720p",
    sizeBytes: download.file_size,
    expiresAt: download.expires_at,
    subtitleTrackId: download.subtitle_track_id ?? null,
  };
}

/** The authenticated user's active downloads — `GET /api/v1/downloads`. */
export function useDownloads() {
  return useQuery({
    queryKey: downloadKeys.all,
    queryFn: async () => {
      const downloads = assertOk(await client.downloads.list.get({}));
      return downloads.map(toDownloadRow);
    },
  });
}

/** The quality tiers available for an item's download (source-aware ladder). */
export function useDownloadTiers(itemId: string) {
  return useQuery({
    queryKey: downloadKeys.tiers(itemId),
    queryFn: async () => assertOk(await client.downloads.items.download.options.get(itemId)),
    enabled: itemId.length > 0,
    // The ladder only changes on re-probe — keep it warm across dialog reopens.
    staleTime: 5 * 60_000,
  });
}

export interface RequestDownloadInput {
  tier: string | null;
  subtitleTrackId: string | null;
}

/** Request a download (transcode + cache), then refresh the manager list. */
export function useRequestDownload(itemId: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ tier, subtitleTrackId }: RequestDownloadInput) =>
      assertOk(
        await client.downloads.items.download.post(itemId, {
          device_id: BROWSER_DEVICE_ID,
          tier,
          subtitle_track_id: subtitleTrackId,
        }),
      ),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
    },
  });
}

/** Delete one download (row + cached file). */
export function useDeleteDownload() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => assertOk(await client.downloads.deleteById.delete(id)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
    },
  });
}
