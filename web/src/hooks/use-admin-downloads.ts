import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { adminDownloadKeys, systemKeys } from "@/lib/query-keys";

/** Every download across all users, expired included (admin Storage page). */
export function useAdminDownloads() {
  return useQuery({
    queryKey: adminDownloadKeys.all,
    queryFn: async () => assertOk(await client.downloads.admin.list.get()),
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
      // Deleting a download frees data-dir space — the same page's disk gauge
      // (`useSystemStorage`) must refetch too.
      void queryClient.invalidateQueries({ queryKey: systemKeys.storage });
    },
  });
}
