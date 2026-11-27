import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { adminDownloadKeys, downloadKeys, jobKeys, systemKeys } from "@/lib/query-keys";

/** Every download across all users, expired included (admin Storage page). */
export function useAdminDownloads() {
  return useQuery({
    queryKey: adminDownloadKeys.all,
    queryFn: async () => assertOk(await client.downloads.admin.list.get()),
    // Admins watch this table from the Storage page while users start and
    // finish downloads elsewhere. 30 s is enough for that cadence; the list is
    // unbounded and stats each ready artifact, so a faster poll is not free.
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
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: adminDownloadKeys.all });
      // Deleting a download cancels its job and may remove the owner's row.
      void queryClient.invalidateQueries({ queryKey: jobKeys.all });
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
      // Deleting a download frees data-dir space — the same page's disk gauge
      // (`useSystemStorage`) must refetch too.
      void queryClient.invalidateQueries({ queryKey: systemKeys.storage });
    },
  });
}
