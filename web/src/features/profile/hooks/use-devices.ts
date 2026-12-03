import { useCallback } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { useSseEvents } from "@/hooks/use-event-source";
import { deviceKeys } from "@/lib/query-keys";

export function useOwnDevices() {
  return useQuery({
    queryKey: deviceKeys.own,
    queryFn: async () => assertOk(await client.me.devices.get()),
  });
}

export function useRenameDevice() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ id, name }: { id: string; name: string | null }) => {
      const result = await client.me.devices.patch.patch(id, { name });
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: deviceKeys.own });
    },
  });
}

export function useRevokeDevice() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      const result = await client.me.devices.revoke.post(id);
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: deviceKeys.own });
    },
  });
}

/** Merge one of the caller's devices into another (same account). */
export function useMergeDevice() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ id, targetId }: { id: string; targetId: string }) => {
      const result = await client.me.devices.merge.post(id, { target_id: targetId });
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: deviceKeys.own });
    },
  });
}

/** Every device with its owner for the admin Devices page. Live-updates on
 *  `session.revoked` (an Admin-audience event) and on every SSE reconnect. */
export function useAdminDevices() {
  const queryClient = useQueryClient();
  const invalidate = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: deviceKeys.all });
  }, [queryClient]);
  useSseEvents(["session.revoked"], invalidate, invalidate);
  return useQuery({
    queryKey: deviceKeys.all,
    queryFn: async () => assertOk(await client.devices.list.get()),
  });
}

/** Revoke every session on a device (admin). */
export function useAdminRevokeDevice() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      const result = await client.devices.revoke.post(id);
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: deviceKeys.all });
    },
  });
}
