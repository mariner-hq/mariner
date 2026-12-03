import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { useSseEvents } from "@/hooks/use-event-source";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { adminDownloadKeys, downloadKeys, jobKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

export type JobRow = components["schemas"]["JobResponse"];
export type JobList = components["schemas"]["JobListResponse"];
export type JobRun = components["schemas"]["JobRunResponse"];
export type JobSummary = components["schemas"]["JobSummaryResponse"];

export interface JobListFilter {
  status?: string;
  kind?: string;
  limit?: number;
  offset?: number;
}

/** One page of the admin job queue, live via `job.updated` (enqueue, claim,
 *  throttled progress, terminal verdicts). The 2 s/5 s poll is only a fallback
 *  for a dropped stream; reconnect refetches the snapshot. */
export function useJobs(filter: JobListFilter = {}) {
  const queryClient = useQueryClient();
  const invalidate = () => {
    // Targeted: only this filter's page — never a blanket admin-jobs wipe.
    void queryClient.invalidateQueries({ queryKey: jobKeys.list(filter) });
  };
  useSseEvents(["job.updated"], invalidate, invalidate);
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
    // Work can be enqueued from another tab, so the backstop must still notice
    // it if the stream drops. Background tabs pause.
    refetchInterval: (query) => {
      const jobs = query.state.data?.jobs;
      const active = jobs?.some(
        (job) => job.status === "queued" || job.status === "running",
      );
      return active ? 2_000 : 5_000;
    },
    refetchOnWindowFocus: true,
  });
}

/** Driven by `job.updated` with the same poll fallback, so the counts stay
 *  live while the table is filtered or paginated. */
export function useJobSummary(active: boolean) {
  const queryClient = useQueryClient();
  const invalidate = () => {
    void queryClient.invalidateQueries({ queryKey: jobKeys.summary() });
  };
  useSseEvents(["job.updated"], invalidate, invalidate);
  return useQuery({
    queryKey: jobKeys.summary(),
    queryFn: async () => assertOk(await client.jobs.admin.summary.get({})),
    refetchInterval: active ? 2_000 : 5_000,
    refetchOnWindowFocus: true,
  });
}

export function useJobRuns(jobId: string | null) {
  return useQuery({
    queryKey: jobKeys.runs(jobId ?? ""),
    queryFn: async () =>
      assertOk(await client.jobs.admin.runs.get(jobId ?? "", { limit: 20 })),
    enabled: jobId != null,
  });
}

export function useCancelJob() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => assertOk(await client.jobs.admin.cancel.post(id)),
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: jobKeys.all });
      // A cancelled/retried job changes the download that owns it.
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
      void queryClient.invalidateQueries({ queryKey: adminDownloadKeys.all });
    },
  });
}

/** Fresh budgets, history kept. */
export function useRetryJob() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => assertOk(await client.jobs.admin.retry.post(id)),
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: jobKeys.all });
      // A cancelled/retried job changes the download that owns it.
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
      void queryClient.invalidateQueries({ queryKey: adminDownloadKeys.all });
    },
  });
}
