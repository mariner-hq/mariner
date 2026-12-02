import { useCallback } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { useSseEvents } from "@/hooks/use-event-source";
import { backupKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type BackupResponse = components["schemas"]["BackupResponse"];
type RestoreAcceptedResponse = components["schemas"]["RestoreAcceptedResponse"];

/** Every backup row, newest first (admin Backups page).
 *
 * Live-updates on the server's `backup.created` / `backup.restored` events
 * (admin audience) and on every SSE (re)connect, so a backup taken from
 * another tab or by a scheduled task appears without a manual refresh. */
export function useBackups() {
  const queryClient = useQueryClient();
  const invalidate = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: backupKeys.all });
  }, [queryClient]);
  useSseEvents(["backup.created", "backup.restored"], invalidate, invalidate);
  return useQuery({
    queryKey: backupKeys.all,
    queryFn: async () => assertOk(await client.backups.list.get()),
  });
}

/** Create a backup — synchronous snapshot + row. */
export function useCreateBackup() {
  const queryClient = useQueryClient();
  return useMutation<BackupResponse, unknown, void>({
    mutationFn: async () => assertOk(await client.backups.list.post()),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: backupKeys.all });
    },
  });
}

/** Delete a backup (row + file). Idempotent. */
export function useDeleteBackup() {
  const queryClient = useQueryClient();
  return useMutation<void, unknown, string>({
    mutationFn: async (id) => {
      const result = await client.backups.deleteById.delete(id);
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: backupKeys.all });
    },
  });
}

/** Request a restore — full-DB rollback applied at next boot (202). */
export function useRestoreBackup() {
  const queryClient = useQueryClient();
  return useMutation<RestoreAcceptedResponse, unknown, string>({
    mutationFn: async (id) => assertOk(await client.backups.restore.post(id)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: backupKeys.all });
    },
  });
}
