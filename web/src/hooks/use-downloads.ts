import { useQuery } from "@tanstack/react-query";
import { mockDownloadOptions, mockDownloads } from "@/lib/mock";
import { downloadKeys } from "@/lib/query-keys";

export type { MockDownload } from "@/lib/mock";

export function useDownloads() {
  return useQuery({
    queryKey: downloadKeys.all,
    queryFn: async () => mockDownloads,
    initialData: mockDownloads,
  });
}

/** Quality + device options for the download dialog (becomes a devices/qualities
 *  endpoint at the swap — until then it's a typed fixture). */
export function useDownloadOptions() {
  return useQuery({
    queryKey: downloadKeys.options,
    queryFn: async () => mockDownloadOptions,
    initialData: mockDownloadOptions,
  });
}
