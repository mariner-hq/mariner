import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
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

/** Every device with its owner — the admin Devices page. */
export function useAdminDevices() {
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
