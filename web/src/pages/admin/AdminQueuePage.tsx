import { useState } from "react";
import { History, ListChecks, RotateCcw, Square } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Progress } from "@/components/ui/Progress";
import { Select } from "@/components/ui/Select";
import { Skeleton } from "@/components/ui/Skeleton";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/Table";
import {
  useCancelJob,
  useJobRuns,
  useJobs,
  useRetryJob,
  type JobRow,
} from "@/hooks/use-jobs";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";

const STATUS_VARIANTS: Record<string, "muted" | "accent" | "warning" | "destructive" | "outline"> = {
  queued: "outline",
  running: "accent",
  succeeded: "muted",
  failed: "destructive",
  cancelled: "warning",
};

/** The job's human status: the parked label beats "running" for a waiting job. */
function statusLabel(job: JobRow): string {
  if (job.waiting_reason != null) {
    return strings.admin.queue.waiting;
  }
  return strings.admin.queue.statusLabels[job.status] ?? strings.admin.queue.unknownStatus;
}

function statusVariant(job: JobRow): "muted" | "accent" | "warning" | "destructive" | "outline" {
  if (job.waiting_reason != null) {
    return "outline";
  }
  return STATUS_VARIANTS[job.status] ?? "muted";
}

function ProgressCell({ job }: { job: JobRow }) {
  const progress = job.progress;
  const percent =
    progress != null && progress.total != null && progress.total > 0
      ? Math.min(100, (progress.done / progress.total) * 100)
      : null;
  if (job.status === "running") {
    return (
      <div className="w-36">
        <Progress
          value={percent ?? 0}
          indeterminate={percent == null}
          aria-label={strings.admin.queue.progress}
        />
        <p className="mt-1 text-label-sm text-on-surface-variant">
          {percent == null ? "—" : `${Math.round(percent)}%`}
        </p>
      </div>
    );
  }
  if (job.status === "queued") {
    return <span className="text-label-md text-on-surface-variant">—</span>;
  }
  return (
    <span className="text-label-md text-on-surface-variant">
      {percent == null ? "—" : `${Math.round(percent)}%`}
    </span>
  );
}

/**
 * Admin job queue — every one-off job the server has run, with live progress,
 * attempt counts, cancellation and retry. Downloads enqueue here; the panel is
 * the operator's view of what the server is actually doing.
 */
export function AdminQueuePage() {
  const [status, setStatus] = useState("all");
  const [historyJobId, setHistoryJobId] = useState<string | null>(null);
  const filter = {
    status: status === "all" ? undefined : status,
    limit: 100,
  };
  const { data, isLoading, isError, refetch } = useJobs(filter);
  const cancelJob = useCancelJob();
  const retryJob = useRetryJob();
  const runs = useJobRuns(historyJobId);

  const jobs = data?.jobs ?? [];
  const actionError = cancelJob.isError || retryJob.isError;

  return (
    <AdminPageLayout title={strings.admin.queue.title} body={strings.admin.queue.body}>
      <div className="mb-4 flex items-end gap-3">
        <div className="w-48">
          <label
            htmlFor="queue-status"
            className="mb-1 block text-label-md uppercase tracking-wider text-on-surface-variant"
          >
            {strings.admin.queue.filterStatus}
          </label>
          <Select
            id="queue-status"
            value={status}
            onChange={(event) => setStatus(event.target.value)}
            options={[
              { value: "all", label: strings.admin.queue.allStatuses },
              ...Object.entries(strings.admin.queue.statusLabels).map(([value, label]) => ({
                value,
                label,
              })),
            ]}
            className="w-full"
          />
        </div>
        {data != null && (
          <p className="text-label-md text-on-surface-variant">
            {strings.admin.queue.showing(jobs.length, data.total)}
          </p>
        )}
      </div>

      {isLoading ? (
        <div className="space-y-2">
          <Skeleton className="h-12 w-full rounded-lg" />
          <Skeleton className="h-12 w-full rounded-lg" />
        </div>
      ) : isError ? (
        <ErrorState
          title={strings.admin.queue.error}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.admin.queue.tryAgain}
            </Button>
          }
        />
      ) : jobs.length === 0 ? (
        <EmptyState title={strings.admin.queue.empty} body={strings.admin.queue.emptyBody} />
      ) : (
        <div className="overflow-x-auto rounded-xl border border-outline-variant/30">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>{strings.admin.queue.kind}</TableHead>
                <TableHead>{strings.admin.queue.owner}</TableHead>
                <TableHead>{strings.admin.queue.status}</TableHead>
                <TableHead>{strings.admin.queue.progress}</TableHead>
                <TableHead>{strings.admin.queue.attempts}</TableHead>
                <TableHead>{strings.admin.queue.started}</TableHead>
                <TableHead className="text-right">{strings.admin.queue.actions}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {jobs.map((job) => {
                const canCancel = job.status === "queued" || job.status === "running";
                const canRetry = job.status === "failed" || job.status === "cancelled";
                return (
                  <TableRow key={job.id}>
                    <TableCell>
                      <div className="flex items-center gap-2">
                        <ListChecks className="h-4 w-4 text-on-surface-variant" aria-hidden="true" />
                        <div className="min-w-0">
                          <p className="truncate font-medium text-on-surface">{job.label}</p>
                          {job.subject != null && (
                            <p className="truncate text-label-sm text-on-surface-variant">
                              {job.subject}
                            </p>
                          )}
                        </div>
                      </div>
                    </TableCell>
                    <TableCell className="text-on-surface-variant">
                      {job.owner_username ?? strings.admin.queue.system}
                    </TableCell>
                    <TableCell>
                      <Badge variant={statusVariant(job)} dot>
                        {statusLabel(job)}
                      </Badge>
                    </TableCell>
                    <TableCell>
                      <ProgressCell job={job} />
                    </TableCell>
                    <TableCell className="text-on-surface-variant">
                      {strings.admin.queue.attempt(job.attempts, job.max_attempts)}
                    </TableCell>
                    <TableCell className="text-on-surface-variant">
                      {job.started_at == null ? "—" : formatRelativeTime(job.started_at)}
                    </TableCell>
                    <TableCell>
                      <div className="flex items-center justify-end gap-1">
                        <Button
                          variant="ghost"
                          size="icon"
                          aria-label={strings.admin.queue.history}
                          onClick={() => setHistoryJobId(job.id)}
                        >
                          <History className="h-4 w-4" aria-hidden="true" />
                        </Button>
                        {canCancel && (
                          <Button
                            variant="ghost"
                            size="icon"
                            aria-label={strings.admin.queue.cancelJob}
                            onClick={() => cancelJob.mutate(job.id)}
                            disabled={cancelJob.isPending}
                          >
                            <Square className="h-4 w-4" aria-hidden="true" />
                          </Button>
                        )}
                        {canRetry && (
                          <Button
                            variant="ghost"
                            size="icon"
                            aria-label={strings.admin.queue.retryJob}
                            onClick={() => retryJob.mutate(job.id)}
                            disabled={retryJob.isPending}
                          >
                            <RotateCcw className="h-4 w-4" aria-hidden="true" />
                          </Button>
                        )}
                      </div>
                    </TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        </div>
      )}

      {actionError && (
        <p role="alert" className="mt-4 text-label-md text-error">
          {strings.admin.queue.actionFailed}
        </p>
      )}

      <Dialog
        open={historyJobId != null}
        onOpenChange={(open) => {
          if (!open) setHistoryJobId(null);
        }}
        title={strings.admin.queue.historyTitle}
      >
        {runs.isLoading ? (
          <Skeleton className="h-16 w-full rounded-lg" />
        ) : (runs.data ?? []).length === 0 ? (
          <p className="text-body-md text-on-surface-variant">
            {strings.admin.queue.historyEmpty}
          </p>
        ) : (
          <ul className="space-y-2">
            {(runs.data ?? []).map((run) => (
              <li
                key={run.id}
                className="rounded-lg border border-outline-variant/30 p-3 text-label-md"
              >
                <div className="flex items-center justify-between gap-3">
                  <span className="text-on-surface">
                    {strings.admin.queue.attemptOnly(run.attempt)}
                  </span>
                  <Badge
                    variant={
                      run.status === "succeeded"
                        ? "muted"
                        : run.status === "cancelled" || run.status === "interrupted"
                          ? "warning"
                          : "destructive"
                    }
                  >
                    {strings.admin.queue.runStatusLabels[run.status] ?? run.status}
                  </Badge>
                </div>
                <p className="mt-1 text-on-surface-variant">
                  {formatRelativeTime(run.started_at)}
                  {run.summary ? ` · ${run.summary}` : ""}
                  {run.error ? ` · ${run.error}` : ""}
                </p>
              </li>
            ))}
          </ul>
        )}
      </Dialog>
    </AdminPageLayout>
  );
}
