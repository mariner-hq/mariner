import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { components } from "@/types/api";
import { assertSuccess, assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { homeKeys, libraryKeys, systemKeys } from "@/lib/query-keys";

export type { DetectedFolder } from "@/lib/mock";

type LibraryResponse = components["schemas"]["LibraryResponse"];
type CreateLibraryRequest = components["schemas"]["CreateLibraryRequest"];
type UpdateLibraryRequest = components["schemas"]["UpdateLibraryRequest"];

/** The admin pages only need the resolved data to decide whether to keep polling. */
type RefetchIntervalFn = (query: {
  state: { data?: LibraryResponse[] | undefined };
}) => number | false;

/** Library list; `options.refetchInterval` passes through so admin pages can poll
 *  while a scan or background run is active. */
export function useLibraries(options?: {
  refetchInterval?: number | false | RefetchIntervalFn;
}) {
  return useQuery({
    queryKey: libraryKeys.all,
    queryFn: async () => assertOk(await client.libraries.list.get()),
    ...options,
  });
}

export function useLibrary(id: string) {
  return useQuery({
    queryKey: libraryKeys.detail(id),
    queryFn: async () => assertOk(await client.libraries.getById.get(id)),
    // The library route defaults the search param to "" (= first library), so skip
    // the fetch until the caller resolved a real id.
    enabled: id.length > 0,
  });
}

/** Media folders detected for the setup wizard and the library form; `path` scopes
 *  the probe to that folder and is part of the key so switching refetches. */
export function useDetectedFolders(path?: string) {
  const trimmed = path?.trim();
  return useQuery({
    queryKey: libraryKeys.detectedFolders(trimmed ?? undefined),
    queryFn: async () => assertOk(await client.libraries.detect_folders.get({ path: trimmed ?? undefined })),
    // Without a path the probe walks the common media roots — the wizard's default.
    enabled: true,
  });
}

/** Library mutations change the admin overview's counts and bytes; invalidate or it
 *  keeps stale numbers until refresh. */
function invalidateOverviewData(queryClient: ReturnType<typeof useQueryClient>) {
  void queryClient.invalidateQueries({ queryKey: systemKeys.info });
  void queryClient.invalidateQueries({ queryKey: systemKeys.storage });
}

export function useCreateLibrary() {
  const queryClient = useQueryClient();
  return useMutation<LibraryResponse, unknown, CreateLibraryRequest>({
    mutationFn: async (body) => assertOk(await client.libraries.list.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
      invalidateOverviewData(queryClient);
    },
  });
}

export function useUpdateLibrary() {
  const queryClient = useQueryClient();
  return useMutation<LibraryResponse, unknown, { id: string; body: UpdateLibraryRequest }>({
    mutationFn: async ({ id, body }) => assertOk(await client.libraries.update.put(id, body)),
    onSuccess: (_data, { id }) => {
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.detail(id) });
      void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
      invalidateOverviewData(queryClient);
    },
  });
}

export function useDeleteLibrary() {
  const queryClient = useQueryClient();
  return useMutation<void, unknown, string>({
    mutationFn: async (id) => {
      assertSuccess(await client.libraries.deleteById.delete(id));
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
      invalidateOverviewData(queryClient);
    },
  });
}
