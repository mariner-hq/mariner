import { PAGE_SIZE } from "@/lib/list-page";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertSuccess, assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { adminDownloadKeys, downloadKeys, jobKeys, systemKeys } from "@/lib/query-keys";

/** One page across all users, expired downloads included (admin Storage). */
export function useAdminDownloads(offset = 0) {
  return useQuery({
    queryKey: adminDownloadKeys.page(offset),
    queryFn: async () => assertOk(await client.downloads.admin.list.get({ offset, limit: PAGE_SIZE })),
    // Admins watch this table while users start/finish downloads elsewhere; 30 s
    // limits filesystem checks to the visible page.
    refetchInterval: 30_000,
    refetchOnWindowFocus: true,
  });
}

/** Delete any download record (owner check bypassed) + its cache file. */
export function useDeleteAdminDownload() {
  const queryClient = useQueryClient();
  return useMutation<void, unknown, string>({
    mutationFn: async (id) => {
      const result = await client.downloads.admin.deleteById.delete(id);
      assertSuccess(result);
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: adminDownloadKeys.all });
      // Deleting a download cancels its job and may remove the owner's row.
      void queryClient.invalidateQueries({ queryKey: jobKeys.all });
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
      // Deleting frees data-dir space, so the page's disk gauge must refetch too.
      void queryClient.invalidateQueries({ queryKey: systemKeys.storage });
    },
  });
}
