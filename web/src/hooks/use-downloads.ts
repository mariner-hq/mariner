import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { adminDownloadKeys, downloadKeys, jobKeys } from "@/lib/query-keys";
import { useSseEvents } from "@/hooks/use-event-source";
import type { components } from "@/types/api";

export type DownloadResponse = components["schemas"]["DownloadResponse"];
export type DownloadOptions = components["schemas"]["DownloadOptionsResponse"];
export type DownloadTier = components["schemas"]["DownloadTierResponse"];
export type DownloadCodec = components["schemas"]["DownloadCodecResponse"];
export type DownloadOriginal = components["schemas"]["DownloadOriginalResponse"];

export type DownloadStatus = "queued" | "waiting" | "preparing" | "ready" | "failed" | "cancelled";

const STATUSES: readonly DownloadStatus[] = [
  "queued",
  "waiting",
  "preparing",
  "ready",
  "failed",
  "cancelled",
];

function toStatus(value: string): DownloadStatus {
  return STATUSES.includes(value as DownloadStatus) ? (value as DownloadStatus) : "queued";
}

export interface DownloadProgress {
  done: number;
  total: number | null;
  unit: string;
  percent: number | null;
  rate: number | null;
}

/** A download row shaped for the manager page (mapped at the hook boundary). */
export interface DownloadRow {
  id: string;
  title: string;
  status: DownloadStatus;
  /** Quality tier label (e.g. `720p`). */
  quality: string;
  /** Container + codec summary (e.g. `MP4 · H264`). */
  format: string;
  sizeBytes: number | null;
  estimatedBytes: number;
  progress: DownloadProgress | null;
  waitingReason: string | null;
  deviceLabel: string | null;
  /** `null` = never expires (`ttl_seconds = 0`). */
  expiresAt: number | null;
  subtitleTrackId: string | null;
  error: string | null;
}

function toDownloadRow(download: DownloadResponse): DownloadRow {
  return {
    id: download.id,
    title: download.title,
    status: toStatus(download.status),
    quality: download.tier_name,
    format: `${download.container.toUpperCase()} · ${download.video_codec.toUpperCase()}`,
    sizeBytes: download.file_size ?? null,
    estimatedBytes: download.estimated_bytes,
    progress: download.progress
      ? {
          done: download.progress.done,
          total: download.progress.total ?? null,
          unit: download.progress.unit,
          percent: download.progress.percent ?? null,
          rate: download.progress.rate ?? null,
        }
      : null,
    waitingReason: download.waiting_reason ?? null,
    deviceLabel: download.device_label ?? null,
    expiresAt: download.expires_at ?? null,
    subtitleTrackId: download.subtitle_track_id ?? null,
    error: download.error ?? null,
  };
}

/**
 * The authenticated user's downloads — live state included.
 *
 * The server publishes an owner-scoped `download.updated` hint on every
 * meaningful transition (queued/waiting, coalesced 1/s preparation progress,
 * ready, failed, cancelled, and retention when a row disappears). The list is
 * ONE cache entry, so a single `downloadKeys.all` invalidation refetches it;
 * the tier ladder (`downloadKeys.tiers`) is a separate key and is not touched.
 * A (re)connect invalidates once so events missed while the stream was down
 * are healed.
 *
 * The 2 s/5 s refetch interval is a BACKSTOP, not the primary path: it covers
 * a browser without `EventSource`, a dropped stream, and changes made on
 * another device while the event is in flight.
 */
export function useDownloads() {
  const queryClient = useQueryClient();
  useSseEvents(
    ["download.updated"],
    () => {
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
    },
    () => {
      // Reconnect is a recovery point: refetch the authoritative snapshot.
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
    },
  );

  return useQuery({
    queryKey: downloadKeys.all,
    queryFn: async () => {
      const downloads = assertOk(await client.downloads.list.get({}));
      return downloads.map(toDownloadRow);
    },
    // Fallback only: preparation progress is numeric and persisted at most
    // 1/s, and SSE carries it live. Keep polling while the page is open so a
    // missed hint (or another device's change) still converges.
    refetchInterval: (query) => {
      const rows = query.state.data;
      const active = rows?.some(
        (row) => row.status === "queued" || row.status === "waiting" || row.status === "preparing",
      );
      return active ? 2_000 : 5_000;
    },
    refetchOnWindowFocus: true,
  });
}

/** Original file, quality ladder and encodable codecs for one item. */
export function useDownloadOptions(itemId: string) {
  return useQuery({
    queryKey: downloadKeys.tiers(itemId),
    queryFn: async () => assertOk(await client.downloads.items.download.options.get(itemId)),
    enabled: itemId.length > 0,
    // The ladder/codecs only change on re-probe or an encoder change.
    staleTime: 5 * 60_000,
  });
}

export interface RequestDownloadInput {
  tier: string | null;
  videoCodec: string | null;
  subtitleTrackId: string | null;
}

/** Enqueue a prepared copy, then refresh the manager list. */
export function useRequestDownload(itemId: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ tier, videoCodec, subtitleTrackId }: RequestDownloadInput) =>
      assertOk(
        await client.downloads.items.download.post(itemId, {
          tier,
          video_codec: videoCodec,
          subtitle_track_id: subtitleTrackId,
        }),
      ),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
      void queryClient.invalidateQueries({ queryKey: jobKeys.all });
    },
  });
}

/** Ask a queued/preparing download to stop. */
export function useCancelDownload() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => assertOk(await client.downloads.cancel.post(id)),
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
      void queryClient.invalidateQueries({ queryKey: jobKeys.all });
    },
  });
}

/** Retry a failed/cancelled preparation in place. */
export function useRetryDownload() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => assertOk(await client.downloads.retry.post(id)),
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
      void queryClient.invalidateQueries({ queryKey: jobKeys.all });
    },
  });
}

/** Delete one download (row + artifact; the preparation is cancelled first). */
export function useDeleteDownload() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => assertOk(await client.downloads.deleteById.delete(id)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
      void queryClient.invalidateQueries({ queryKey: jobKeys.all });
      void queryClient.invalidateQueries({ queryKey: adminDownloadKeys.all });
    },
  });
}
