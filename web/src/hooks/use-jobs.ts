import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { jobKeys } from "@/lib/query-keys";
import { useSseEvents } from "@/hooks/use-event-source";
import type { components } from "@/types/api";

export type JobRow = components["schemas"]["JobResponse"];
export type JobList = components["schemas"]["JobListResponse"];
export type JobRun = components["schemas"]["JobRunResponse"];

export interface JobListFilter {
  status?: string;
  kind?: string;
  limit?: number;
  offset?: number;
}

/** State transitions arrive on the shared SSE stream; the list is the source of
 *  truth, so a transition just invalidates it. Progress numbers are polled only
 *  while a row is active — the queue persists them at most once per second. */
const JOB_EVENTS = ["job.state", "job.progress"] as const;

/** One page of the on-demand job queue (admin only). */
export function useJobs(filter: JobListFilter = {}) {
  const queryClient = useQueryClient();
  useSseEvents(JOB_EVENTS, (payload) => {
    if (
      payload.event === "job.progress" &&
      typeof payload.job_id === "string" &&
      typeof payload.done === "number"
    ) {
      // Patch in place: progress is numeric and the row identity is stable.
      queryClient.setQueriesData<JobList>({ queryKey: jobKeys.all }, (current) =>
        current == null
          ? current
          : {
              ...current,
              jobs: current.jobs.map((job) =>
                job.id === payload.job_id
                  ? {
                      ...job,
                      status: "running",
                      progress: {
                        done: payload.done as number,
                        total: (payload.total as number | null | undefined) ?? null,
                        unit: String(payload.unit ?? "us"),
                        rate: null,
                      },
                    }
                  : job,
              ),
            },
      );
      return;
    }
    // Any state transition is authoritative only after a refetch.
    void queryClient.invalidateQueries({ queryKey: jobKeys.all });
  });
  return useQuery({
    queryKey: jobKeys.list(filter),
    queryFn: async () =>
      assertOk(
        await client.jobs.admin.list.get({
          status: filter.status,
          kind: filter.kind,
          limit: filter.limit,
          offset: filter.offset,
        }),
      ),
    refetchInterval: (query) => {
      const data = query.state.data;
      const active = data?.jobs.some(
        (job) => job.status === "queued" || job.status === "running",
      );
      return active ? 5_000 : false;
    },
  });
}

/** Attempt history for one job; disabled until a job is selected. */
export function useJobRuns(jobId: string | null) {
  return useQuery({
    queryKey: jobKeys.runs(jobId ?? ""),
    queryFn: async () =>
      assertOk(await client.jobs.admin.runs.get(jobId ?? "", { limit: 20 })),
    enabled: jobId != null,
  });
}

/** Ask a queued/running job to stop. */
export function useCancelJob() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => assertOk(await client.jobs.admin.cancel.post(id)),
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: jobKeys.all });
    },
  });
}

/** Retry a failed/cancelled job in place (fresh budgets, history kept). */
export function useRetryJob() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => assertOk(await client.jobs.admin.retry.post(id)),
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: jobKeys.all });
    },
  });
}
