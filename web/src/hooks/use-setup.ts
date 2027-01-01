import { queryOptions, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { setupKeys } from "@/lib/query-keys";

const setupStatus = queryOptions({
  queryKey: setupKeys.status,
  queryFn: async ({ signal }) => assertOk(await client.admin.setup.get({
    signal: AbortSignal.any([signal, AbortSignal.timeout(3000)]),
  })),
  retry: false,
  networkMode: "always",
  staleTime: 0,
});

export function useSetupStatus() {
  return useQuery(setupStatus);
}

export function useCompleteSetup() {
  const cache = useQueryClient();
  return useMutation({
    networkMode: "always",
    mutationFn: async () => {
      assertOk(await client.admin.setup.put({ signal: AbortSignal.timeout(10000) }));
    },
    onSuccess: async () => {
      await cache.cancelQueries({ queryKey: setupStatus.queryKey });
      cache.setQueryData(setupStatus.queryKey, (old) => old && { ...old, setup_completed: true });
    },
  });
}

/** A failed optional setup check must never block a successful sign-in. */
export function useSetupDestination() {
  const cache = useQueryClient();
  return async () => {
    try {
      const status = await cache.fetchQuery(setupStatus);
      return status.setup_completed === false && status.has_libraries === false ? "/setup" : "/";
    } catch {
      return "/";
    }
  };
}
