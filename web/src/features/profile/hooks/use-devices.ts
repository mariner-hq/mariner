import { useCallback } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { useSseEvents } from "@/hooks/use-event-source";
import { deviceKeys } from "@/lib/query-keys";

/** The caller's own devices — `/api/v1/me/devices`. */
export function useOwnDevices() {
  return useQuery({
    queryKey: deviceKeys.own,
    queryFn: async () => assertOk(await client.me.devices.get()),
  });
}

/** Rename one of the caller's devices. */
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

/** Revoke every session on one of the caller's devices. */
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

/** Every device with its owner — the admin Devices page.
 *
 * Live-updates on the server's `session.revoked` event (device session counts
 * shrink with it) and on every SSE (re)connect. That event is `Admin`-
 * audience, so this admin view is the only one that receives it; a standard
 * user's own device list (`useOwnDevices`) still relies on its normal
 * refetch. */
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
