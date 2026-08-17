import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { mockDownloadOptions, type MockDownload } from "@/lib/mock";
import { downloadKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type DownloadResponse = components["schemas"]["DownloadResponse"];

export type { MockDownload } from "@/lib/mock";

/** Map a server download row to the page's display row. The user-facing
 *  downloads DTO (MAR-046) carries `id`/`file_size`/`expires_at`; the item
 *  title lives only on `AdminDownloadResponse`/`ItemResponse` — NOT FOUND on
 *  `DownloadResponse`; needs backend support. A listed download is a
 *  completed, cached rendition (the request endpoint transcodes synchronously
 *  and rows are written only once the cache file exists), so quality is the
 *  fixed 720p profile (MAR-046) and status/progress are "done"/100. */
function toDownloadRow(download: DownloadResponse): MockDownload {
  return {
    id: download.id,
    title: "",
    quality: "720p",
    sizeBytes: download.file_size,
    progress: 100,
    status: "done",
    expiresAt: download.expires_at,
  };
}

/** The authenticated user's active downloads — real `GET /api/v1/downloads`. */
export function useDownloads() {
  return useQuery({
    queryKey: downloadKeys.all,
    queryFn: async () => {
      const downloads = assertOk(await client.downloads.list.get({}));
      return downloads.map(toDownloadRow);
    },
  });
}

/** Quality + device options for the download dialog. No devices/qualities
 *  endpoint exists yet — the typed fixture stays until one lands. */
export function useDownloadOptions() {
  return useQuery({
    queryKey: downloadKeys.options,
    queryFn: async () => mockDownloadOptions,
    initialData: mockDownloadOptions,
  });
}
