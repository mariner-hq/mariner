import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { scheduleKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type ScheduleRequest = components["schemas"]["ScheduleRequest"];

/** Every configured scan schedule — the admin Scan page's schedule editor. */
export function useLibrarySchedules() {
  return useQuery({
    queryKey: scheduleKeys.all,
    queryFn: async () => assertOk(await client.libraries.scan_schedules.get()),
  });
}

/** Create or fully replace one library's schedule (PUT). Refetches the
 *  schedule list. */
export function useUpsertSchedule() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ libraryId, body }: { libraryId: string; body: ScheduleRequest }) =>
      assertOk(await client.libraries.schedule.put(libraryId, body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: scheduleKeys.all });
    },
  });
}

/** Delete a library's schedule (DELETE). Refetches the schedule list. */
export function useDeleteSchedule() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (libraryId: string) => {
      const result = await client.libraries.schedule.delete(libraryId);
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: scheduleKeys.all });
    },
  });
}
