import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { components } from "@/types/api";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { libraryKeys, systemKeys } from "@/lib/query-keys";

export type { DetectedFolder } from "@/lib/mock";

type LibraryResponse = components["schemas"]["LibraryResponse"];
type CreateLibraryRequest = components["schemas"]["CreateLibraryRequest"];
type UpdateLibraryRequest = components["schemas"]["UpdateLibraryRequest"];

/** Shape of the `refetchInterval` callback's query argument — the admin pages
 *  only need the resolved data to decide whether to keep polling. */
type RefetchIntervalFn = (query: {
  state: { data?: LibraryResponse[] | undefined };
}) => number | false;

/** Library list (switcher, admin pages).
 *
 * `options.refetchInterval` is passed through to `useQuery` — the admin
 * pages use it to poll while a scan/background run is active (server
 * authority, scan-pipeline-status Step 9). */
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
    // The library route defaults the search param to "" (= first library) —
    // skip the fetch until the caller resolved a real id.
    enabled: id.length > 0,
  });
}

/** Media folders detected for the setup wizard and the library form's
 *  "Detect folders" helper (MAR-101).
 *
 *  `path` (optional) scopes the probe to that folder's subdirectories — the
 *  library form passes the typed path so suggestions follow the entered
 *  location. Keyed by path so switching the typed path refetches. */
export function useDetectedFolders(path?: string) {
  const trimmed = path?.trim();
  return useQuery({
    queryKey: libraryKeys.detectedFolders(trimmed ?? undefined),
    queryFn: async () => assertOk(await client.libraries.detect_folders.get({ path: trimmed ?? undefined })),
    // Without an explicit path the probe walks the common media roots — that
    // is the setup wizard's default surface, fetched on demand.
    enabled: true,
  });
}

/** A library mutation changes the counts/storage the admin overview renders
 *  (library count, media counts, missing-metadata/needs-review buckets, bytes)
 *  — invalidate those too, or the overview keeps stale numbers until refresh. */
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
      invalidateOverviewData(queryClient);
    },
  });
}

export function useDeleteLibrary() {
  const queryClient = useQueryClient();
  return useMutation<void, unknown, string>({
    mutationFn: async (id) => {
      await client.libraries.deleteById.delete(id);
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      invalidateOverviewData(queryClient);
    },
  });
}
