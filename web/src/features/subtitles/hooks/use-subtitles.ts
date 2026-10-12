import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { subtitleKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

export type SubtitleTrack = components["schemas"]["SubtitleResponse"];
export type SubtitleCandidate = components["schemas"]["SubtitleCandidateResponse"];

/** Discoverable subtitle tracks for one media item. */
export function useSubtitleTracks(itemId: string, enabled = true) {
  return useQuery({
    queryKey: subtitleKeys.list(itemId),
    queryFn: async () => assertOk(await client.subtitles.items.subtitles.get(itemId)),
    enabled: enabled && itemId.length > 0,
  });
}

function candidateBody(candidate: SubtitleCandidate) {
  return {
    provider: candidate.provider,
    provider_file_id: candidate.provider_file_id,
    language: candidate.language ?? null,
    title: candidate.title ?? null,
    release_name: candidate.release_name ?? null,
    forced: candidate.forced,
    hearing_impaired: candidate.hearing_impaired,
  };
}

/** Search the configured providers for candidate subtitles. */
export function useSearchSubtitles(itemId: string) {
  return useMutation({
    mutationFn: async () => assertOk(await client.subtitles.items.subtitles.search.get(itemId)),
  });
}

/** Download a candidate, then refresh the item's track list. */
export function useDownloadSubtitle(itemId: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (candidate: SubtitleCandidate) =>
      assertOk(
        await client.subtitles.items.subtitles.download.post(itemId, candidateBody(candidate)),
      ),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: subtitleKeys.list(itemId) });
    },
  });
}

/** Fetch a candidate's WebVTT preview without storing it. */
export function usePreviewSubtitle(itemId: string) {
  return useMutation({
    mutationFn: async (candidate: SubtitleCandidate) => {
      const result = await client.subtitles.items.subtitles.preview.post(
        itemId,
        candidateBody(candidate),
        { parseAs: "text" },
      );
      if (result.error != null || typeof result.data !== "string") {
        throw new Error("subtitle preview failed");
      }
      return result.data;
    },
  });
}

/** Delete a provider-downloaded subtitle track, then refresh the item's list. */
export function useDeleteSubtitle(itemId: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (trackId: string) => {
      const result = await client.subtitles.items.subtitles.deleteById.delete(itemId, trackId);
      if (result.error != null) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: subtitleKeys.list(itemId) });
    },
  });
}
