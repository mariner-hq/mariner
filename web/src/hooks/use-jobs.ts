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

/** One page of the on-demand job queue (admin only).
 *
 * Live-updates on the server's admin `job.updated` event: the queue publishes
 * it on enqueue, claim, the throttled (≤1/s) progress write, waiting/retry and
 * every terminal verdict, so the list refetches as work moves. The 2 s/5 s
 * poll is now only a fallback for a dropped stream (it keeps the panel alive
 * when SSE is unavailable); reconnect (`onOpen`) refetches the snapshot.
 * The interval stops as soon as no row is active. */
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
    // Fallback poll while the panel is mounted: a job can be enqueued from
    // another tab (a download started by any user), so the backstop must still
    // notice new work if the event stream drops. Background tabs pause.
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

/** Queue totals for the admin header — driven by `job.updated`, with the same
 *  poll kept as a fallback so the counts stay live while the table is filtered
 *  or paginated. */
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
      // A cancelled/retried job changes the download that owns it.
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
      void queryClient.invalidateQueries({ queryKey: adminDownloadKeys.all });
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
      // A cancelled/retried job changes the download that owns it.
      void queryClient.invalidateQueries({ queryKey: downloadKeys.all });
      void queryClient.invalidateQueries({ queryKey: adminDownloadKeys.all });
    },
  });
}
