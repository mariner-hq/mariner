import { PAGE_SIZE } from "@/lib/list-page";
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

export interface DownloadRow {
  id: string;
  title: string;
  status: DownloadStatus;
  quality: string;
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

/** The user's downloads, live via the owner-scoped `download.updated` hint;
 *  every transition refetches the single `downloadKeys.all` entry, and a
 *  reconnect invalidates once to heal missed events. The 2 s/5 s refetch is a
 *  backstop for no-`EventSource` browsers and dropped streams. */
export function useDownloads(offset = 0) {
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
    queryKey: downloadKeys.page(offset),
    queryFn: async () => {
      const page = assertOk(await client.downloads.list.get({ offset, limit: PAGE_SIZE }));
      return { ...page, items: page.items.map(toDownloadRow) };
    },
    // Fallback only — SSE carries progress live; polling lets a missed hint
    // (or another device's change) still converge.
    refetchInterval: (query) => {
      const rows = query.state.data?.items;
      const active = rows?.some(
        (row) => row.status === "queued" || row.status === "waiting" || row.status === "preparing",
      );
      return active ? 2_000 : 5_000;
    },
    refetchOnWindowFocus: true,
  });
}

export function useDownloadOptions(itemId: string) {
  return useQuery({
    queryKey: downloadKeys.tiers(itemId),
    queryFn: async () => assertOk(await client.downloads.items.download.options.get(itemId)),
    enabled: itemId.length > 0,
    // Only changes on re-probe or an encoder change.
    staleTime: 5 * 60_000,
  });
}

export interface RequestDownloadInput {
  tier: string | null;
  videoCodec: string | null;
  subtitleTrackId: string | null;
  hdr?: boolean;
}

export function useRequestDownload(itemId: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ tier, videoCodec, subtitleTrackId, hdr }: RequestDownloadInput) =>
      assertOk(
        await client.downloads.items.download.post(itemId, {
          tier,
          video_codec: videoCodec,
          subtitle_track_id: subtitleTrackId,
          ...(hdr ? { hdr: true } : {}),
        }),
      ),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
      void queryClient.invalidateQueries({ queryKey: jobKeys.all });
    },
  });
}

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

/** Deletes row and artifact; the server cancels preparation first. */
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
