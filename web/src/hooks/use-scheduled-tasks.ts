import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { scheduledTaskKeys } from "@/lib/query-keys";
import { useSseEvents } from "@/hooks/use-event-source";
import type { components } from "@/types/api";

type ScheduleSpec = components["schemas"]["ScheduleSpecDto"];

/** Every scheduled task (admin). Live-updates on `scheduled_task.updated`, which
 *  the engine publishes after each edit *and* each completed run — the HTTP call
 *  is fire-and-forget and returns before the run finishes. */
export function useScheduledTasks() {
  const queryClient = useQueryClient();
  useSseEvents(
    ["scheduled_task.updated"],
    () => {
      void queryClient.invalidateQueries({ queryKey: scheduledTaskKeys.all });
    },
    () => {
      // A reconnect may have missed a run-completed event; refetch the list.
      void queryClient.invalidateQueries({ queryKey: scheduledTaskKeys.all });
    },
  );
  return useQuery({
    queryKey: scheduledTaskKeys.all,
    queryFn: async () => assertOk(await client.scheduled_tasks.admin.list.get()),
  });
}

export function useJobKinds() {
  return useQuery({
    queryKey: scheduledTaskKeys.kinds,
    queryFn: async () => assertOk(await client.scheduled_tasks.admin.job_kinds.get()),
    staleTime: Infinity,
  });
}

export function useTaskRuns(id: string | null) {
  return useQuery({
    queryKey: scheduledTaskKeys.runs(id ?? ""),
    queryFn: async () => {
      if (id === null) throw new Error("no task id");
      return assertOk(await client.scheduled_tasks.admin.runs.get(id));
    },
    enabled: id !== null,
  });
}

function invalidate(queryClient: ReturnType<typeof useQueryClient>) {
  void queryClient.invalidateQueries({ queryKey: scheduledTaskKeys.all });
}

export function useCreateScheduledTask() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (body: components["schemas"]["CreateScheduledTaskRequest"]) => {
      const result = await client.scheduled_tasks.admin.list.post(body);
      if (result.error) throw result.error;
      return result.data;
    },
    onSuccess: () => invalidate(queryClient),
  });
}

export function useUpdateScheduledTask() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({
      id,
      schedule,
      enabled,
    }: {
      id: string;
      schedule: ScheduleSpec;
      enabled: boolean;
    }) => {
      const result = await client.scheduled_tasks.admin.patch.patch(id, { schedule, enabled });
      if (result.error) throw result.error;
    },
    onSuccess: () => invalidate(queryClient),
  });
}

export function useRunScheduledTask() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      const result = await client.scheduled_tasks.admin.run.post(id);
      if (result.error) throw result.error;
    },
    onSuccess: () => invalidate(queryClient),
  });
}

export function useDeleteScheduledTask() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      const result = await client.scheduled_tasks.admin.deleteById.delete(id);
      if (result.error) throw result.error;
    },
    onSuccess: () => invalidate(queryClient),
  });
}
