import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { scheduledTaskKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type ScheduleSpec = components["schemas"]["ScheduleSpecDto"];

/** Every scheduled task (admin). */
export function useScheduledTasks() {
  return useQuery({
    queryKey: scheduledTaskKeys.all,
    queryFn: async () => assertOk(await client.scheduled_tasks.admin.list.get()),
  });
}

/** The registered task kinds (for the create dropdown). */
export function useJobKinds() {
  return useQuery({
    queryKey: scheduledTaskKeys.kinds,
    queryFn: async () => assertOk(await client.scheduled_tasks.admin.job_kinds.get()),
    staleTime: Infinity,
  });
}

/** A task's recent runs. */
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

/** Create a scheduled task. */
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

/** Edit a task's schedule and enabled flag. */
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

/** Run a task immediately. */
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

/** Delete a task. */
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
