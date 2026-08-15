import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { duplicateKeys } from "@/lib/query-keys";
import { useRemoveItem } from "@/hooks/use-remove-item";

/** Probable duplicate groups (same file size + duration) — the admin
 *  Duplicates page's data surface. */
export function useDuplicates() {
  return useQuery({
    queryKey: duplicateKeys.all,
    queryFn: async () => assertOk(await client.admin.duplicates.get()),
  });
}

/** Remove one duplicated item from the library — DB rows and server-owned
 *  caches only; the media file stays on disk and a rescan re-imports it.
 *  Refetches the duplicate groups, the library counters, and the removed
 *  item's detail entry. */
export function useRemoveDuplicateItem() {
  return useRemoveItem(duplicateKeys.all);
}
