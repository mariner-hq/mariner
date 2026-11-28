import { useState } from "react";
import { Link } from "@tanstack/react-router";
import {
  AlertTriangle,
  CheckCircle2,
  Clock,
  Download,
  History,
  ListChecks,
  Loader2,
  RotateCcw,
  Square,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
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
import { Tooltip } from "@/components/ui/Tooltip";
import {
  useCancelJob,
  useJobRuns,
  useJobSummary,
  useJobs,
  useRetryJob,
  type JobRow,
  type JobRun,
} from "@/hooks/use-jobs";
import { formatBytes, formatDuration, formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

const PAGE_SIZE = 25;

const STATUS_VARIANTS: Record<
  string,
  "muted" | "accent" | "warning" | "destructive" | "outline" | "default"
> = {
  queued: "outline",
  // In-progress is informational, not success: reserve the accent for done.
  running: "default",
  succeeded: "accent",
  failed: "destructive",
  cancelled: "muted",
};

/** The job's human status: the parked label beats "running" for a waiting job. */
function statusLabel(job: JobRow): string {
  if (job.waiting_reason != null) {
    return strings.admin.queue.waiting;
  }
  return strings.admin.queue.statusLabels[job.status] ?? strings.admin.queue.unknownStatus;
}

function statusVariant(
  job: JobRow,
): "muted" | "accent" | "warning" | "destructive" | "outline" | "default" {
  if (job.waiting_reason != null) {
    return "outline";
  }
  return STATUS_VARIANTS[job.status] ?? "muted";
}

function isActive(job: JobRow): boolean {
  return job.status === "queued" || job.status === "running";
}

/** The kind's icon — downloads read as downloads even though they are jobs. */
function kindIcon(kind: string): LucideIcon {
  return kind === "download_transcode" ? Download : ListChecks;
}

/** One progress unit in human terms (microseconds → duration, bytes → size). */
function formatUnit(value: number, unit: string): string {
  switch (unit) {
    case "us":
      return formatDuration(value / 1_000_000);
    case "bytes":
      return formatBytes(value);
    case "percent":
      return `${Math.round(value)}%`;
    default:
      return String(Math.round(value));
  }
}

function progressPercent(job: JobRow): number | null {
  const progress = job.progress;
  if (progress == null || progress.total == null || progress.total <= 0) return null;
  return Math.min(100, (progress.done / progress.total) * 100);
}

function ProgressCell({ job }: { job: JobRow }) {
  if (job.status !== "running") {
    return <span className="text-label-md text-on-surface-variant">—</span>;
  }
  const percent = progressPercent(job);
  const progress = job.progress;
  const detail =
    progress == null
      ? null
      : progress.total == null
        ? formatUnit(progress.done, progress.unit)
        : `${formatUnit(progress.done, progress.unit)} / ${formatUnit(progress.total, progress.unit)}`;
  return (
    <div className="w-40">
      <div className="flex items-center gap-2">
        <Progress
          value={percent ?? 0}
          indeterminate={percent == null}
          aria-label={strings.admin.queue.progress}
          className="flex-1"
        />
        <span className="w-10 shrink-0 text-right text-label-sm text-on-surface-variant">
          {percent == null ? "" : `${Math.round(percent)}%`}
        </span>
      </div>
      {detail != null && (
        <p className="mt-1 truncate text-label-sm text-on-surface-variant">{detail}</p>
      )}
    </div>
  );
}

/** Elapsed wall-clock for a started job (live while running). */
function elapsed(job: JobRow): string | null {
  if (job.started_at == null) return null;
  const end = job.finished_at ?? Math.floor(Date.now() / 1000);
  return formatDuration(Math.max(0, end - job.started_at));
}

/** When it started, plus how long it ran (or has been running). The second
 *  line is explicitly labelled so it never reads as a duplicate timestamp. */
function TimingCell({ job }: { job: JobRow }) {
  if (job.started_at == null) {
    return <span className="text-on-surface-variant">{strings.common.none}</span>;
  }
  const duration = elapsed(job);
  return (
    <div className="text-on-surface-variant">
      <p>{formatRelativeTime(job.started_at)}</p>
      {duration != null && (
        <p className="text-label-sm text-on-surface-variant">
          {job.finished_at == null
            ? strings.admin.queue.runningFor(duration)
            : strings.admin.queue.ranFor(duration)}
        </p>
      )}
    </div>
  );
}

/** One header statistic. */
function StatCard({
  label,
  value,
  hint,
  icon: Icon,
  tone,
}: {
  label: string;
  value: number;
  hint: string;
  icon: LucideIcon;
  tone?: "accent" | "error" | "success";
}) {
  return (
    <div className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
      <div className="flex items-center justify-between gap-2">
        <p className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant">
          {label}
        </p>
        <Icon
          className={cn(
            "h-4 w-4",
            tone === "accent" && "text-accent-sea-glass",
            tone === "error" && "text-error",
            tone === "success" && "text-accent-sea-glass",
            tone == null && "text-on-surface-variant",
          )}
          aria-hidden="true"
        />
      </div>
      <p className="mt-2 text-headline-lg font-headline-lg text-on-surface">{value}</p>
      <p className="mt-0.5 truncate text-label-sm text-on-surface-variant">{hint}</p>
    </div>
  );
}

function SummaryRow({
  data,
  isLoading,
  isError,
  onRetry,
}: {
  data: ReturnType<typeof useJobSummary>["data"];
  isLoading: boolean;
  isError: boolean;
  onRetry: () => void;
}) {
  if (isError && data == null) {
    return (
      <div
        role="alert"
        className="flex items-center justify-between gap-3 rounded-xl border border-outline-variant/30 bg-surface-container px-4 py-3"
      >
        <span className="text-label-md text-on-surface-variant">
          {strings.admin.queue.summaryError}
        </span>
        <Button variant="outline" size="sm" onClick={onRetry}>
          {strings.admin.queue.tryAgain}
        </Button>
      </div>
    );
  }
  if (isLoading || data == null) {
    return (
      <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
        {[0, 1, 2, 3].map((index) => (
          <Skeleton key={index} className="h-28 rounded-xl" />
        ))}
      </div>
    );
  }
  return (
    <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
      <StatCard
        label={strings.admin.queue.summaryRunning}
        value={data.running}
        hint={
          data.waiting > 0
            ? strings.admin.queue.summaryWaiting(data.waiting)
            : strings.admin.queue.summaryRunningHint
        }
        icon={Loader2}
        tone={data.running > 0 ? "accent" : undefined}
      />
      <StatCard
        label={strings.admin.queue.summaryQueued}
        value={data.queued}
        hint={strings.admin.queue.summaryQueuedHint}
        icon={Clock}
      />
      <StatCard
        label={strings.admin.queue.summaryFailed}
        value={data.failed}
        hint={strings.admin.queue.summaryFailedHint}
        icon={AlertTriangle}
        tone={data.failed > 0 ? "error" : undefined}
      />
      <StatCard
        label={strings.admin.queue.summaryCompleted}
        value={data.succeeded}
        hint={strings.admin.queue.summaryCompletedHint}
        icon={CheckCircle2}
        tone={data.succeeded > 0 ? "success" : undefined}
      />
    </div>
  );
}

/** The kind's display title with the subject one line beneath it. */
function JobCell({ job }: { job: JobRow }) {
  const Icon = kindIcon(job.kind);
  const subject = job.subject;
  return (
    <div className="flex min-w-0 items-start gap-3">
      <span className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-surface-container-high text-on-surface-variant">
        <Icon className="h-4 w-4" aria-hidden="true" />
      </span>
      <div className="min-w-0">
        <p className="truncate font-medium text-on-surface">{job.label}</p>
        {subject != null ? (
          job.subject_title != null ? (
            <Link
              to="/item/$id"
              params={{ id: subject }}
              className="block truncate text-label-sm text-on-surface-variant hover:text-accent-sea-glass hover:underline"
            >
              {job.subject_title}
            </Link>
          ) : (
            <p className="truncate font-mono text-label-sm text-on-surface-variant">{subject}</p>
          )
        ) : (
          <p className="text-label-sm text-on-surface-variant">
            {strings.admin.queue.serverWide}
          </p>
        )}
      </div>
    </div>
  );
}

/** Attempts, with interruptions called out when the process lost one. */
function AttemptsCell({ job }: { job: JobRow }) {
  const attempts =
    job.max_attempts > 0
      ? `${job.attempts} / ${job.max_attempts}`
      : String(job.attempts);
  return (
    <div className="text-label-md text-on-surface-variant">
      <p>{attempts}</p>
      {job.interruptions > 0 && (
        <p className="text-label-sm text-warning" title={strings.admin.queue.interruptions(job.interruptions)}>
          {strings.admin.queue.interruptions(job.interruptions)}
        </p>
      )}
    </div>
  );
}

/** One row of the attempt-history dialog. */
function RunRow({ run }: { run: JobRun }) {
  const duration =
    run.finished_at == null ? null : formatDuration(Math.max(0, run.finished_at - run.started_at));
  return (
    <TableRow>
      <TableCell className="text-on-surface-variant">
        {strings.admin.queue.runNumber(run.attempt)}
      </TableCell>
      <TableCell>
        <Badge
          variant={
            run.status === "succeeded"
              ? "accent"
              : run.status === "failed"
                ? "destructive"
                : run.status === "cancelled"
                  ? "muted"
                  : "warning"
          }
          dot
        >
          {strings.admin.queue.runStatusLabels[run.status] ?? run.status}
        </Badge>
      </TableCell>
      <TableCell className="text-on-surface-variant">
        {formatRelativeTime(run.started_at)}
      </TableCell>
      <TableCell className="text-on-surface-variant">
        {duration ?? strings.common.none}
      </TableCell>
      <TableCell className="max-w-64">
        {run.error != null ? (
          <span className="block truncate text-error" title={run.error}>
            {run.error}
          </span>
        ) : (
          <span className="block truncate text-on-surface-variant" title={run.summary ?? ""}>
            {run.summary ?? strings.common.none}
          </span>
        )}
      </TableCell>
    </TableRow>
  );
}

/**
 * Admin job queue — every one-off job the server has run, with live totals,
 * filters, pagination, progress, cancellation, retry and attempt history.
 * Downloads enqueue here; this is the operator's view of what the server is
 * actually doing.
 */
export function AdminQueuePage() {
  const [status, setStatus] = useState("all");
  const [kind, setKind] = useState("all");
  const [offset, setOffset] = useState(0);
  const [historyJob, setHistoryJob] = useState<JobRow | null>(null);

  const filter = {
    status: status === "all" ? undefined : status,
    kind: kind === "all" ? undefined : kind,
    limit: PAGE_SIZE,
    offset,
  };
  const { data, isLoading, isError, refetch } = useJobs(filter);
  const jobs = data?.jobs ?? [];
  const total = data?.total ?? 0;
  const active = jobs.some(isActive);
  const summary = useJobSummary(active);
  const queueActive =
    (summary.data?.running ?? 0) + (summary.data?.queued ?? 0) > 0;
  const cancelJob = useCancelJob();
  const retryJob = useRetryJob();
  const runs = useJobRuns(historyJob?.id ?? null);

  const page = Math.floor(offset / PAGE_SIZE) + 1;
  const pages = Math.max(1, Math.ceil(total / PAGE_SIZE));
  const from = total === 0 ? 0 : Math.min(offset + 1, total);
  const to = Math.min(offset + jobs.length, total);
  const actionError = cancelJob.isError || retryJob.isError;
  const filtered = status !== "all" || kind !== "all";

  const changeFilter = (update: () => void) => {
    update();
    setOffset(0);
  };

  return (
    <AdminPageLayout title={strings.admin.queue.title} body={strings.admin.queue.body}>
      <div className="space-y-4">
        <SummaryRow
          data={summary.data}
          isLoading={summary.isLoading}
          isError={summary.isError}
          onRetry={() => void summary.refetch()}
        />

        <div className="flex flex-wrap items-end gap-3 rounded-xl border border-outline-variant/30 bg-surface-container p-3">
          <div className="w-44">
            <label
              htmlFor="queue-status"
              className="mb-1 block text-label-md uppercase tracking-wider text-on-surface-variant"
            >
              {strings.admin.queue.filterStatus}
            </label>
            <Select
              id="queue-status"
              value={status}
              onChange={(event) => changeFilter(() => setStatus(event.target.value))}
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
          <div className="w-52">
            <label
              htmlFor="queue-kind"
              className="mb-1 block text-label-md uppercase tracking-wider text-on-surface-variant"
            >
              {strings.admin.queue.kindFilter}
            </label>
            <Select
              id="queue-kind"
              value={kind}
              onChange={(event) => changeFilter(() => setKind(event.target.value))}
              options={[
                { value: "all", label: strings.admin.queue.allKinds },
                ...(summary.data?.kinds ?? []).map((option) => ({
                  value: option.kind,
                  label: option.label,
                })),
              ]}
              className="w-full"
            />
          </div>
          <div className="ml-auto flex items-center gap-2 pb-1">
            <Tooltip content={strings.admin.queue.liveHint} side="top">
              <span className="inline-flex items-center gap-1.5 text-label-sm text-on-surface-variant">
                <span
                  className={cn(
                    "h-2 w-2 rounded-full",
                    queueActive ? "animate-pulse bg-accent-sea-glass" : "bg-on-surface-variant/40",
                  )}
                  aria-hidden="true"
                />
                {queueActive ? strings.admin.queue.live : strings.admin.queue.idle}
              </span>
            </Tooltip>
            <span className="text-label-sm text-on-surface-variant">
              {strings.admin.queue.range(from, to, total)}
            </span>
          </div>
        </div>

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
              {isLoading ? (
                <TableRow>
                  <TableCell colSpan={7}>
                    <div className="space-y-2 py-2">
                      <Skeleton className="h-10 w-full rounded-lg" />
                      <Skeleton className="h-10 w-full rounded-lg" />
                      <Skeleton className="h-10 w-full rounded-lg" />
                    </div>
                  </TableCell>
                </TableRow>
              ) : jobs.length === 0 ? (
                <TableRow>
                  <TableCell colSpan={7}>
                    {isError ? (
                      <ErrorState
                        title={strings.admin.queue.error}
                        action={
                          <Button variant="outline" onClick={() => void refetch()}>
                            {strings.admin.queue.tryAgain}
                          </Button>
                        }
                      />
                    ) : (
                      <EmptyState
                        title={filtered ? strings.admin.queue.noFiltered : strings.admin.queue.empty}
                        body={filtered ? strings.admin.queue.noFilteredBody : strings.admin.queue.emptyBody}
                        action={
                          filtered ? (
                            <Button
                              variant="outline"
                              onClick={() =>
                                changeFilter(() => {
                                  setStatus("all");
                                  setKind("all");
                                })
                              }
                            >
                              {strings.admin.queue.clearFilters}
                            </Button>
                          ) : undefined
                        }
                      />
                    )}
                  </TableCell>
                </TableRow>
              ) : (
                jobs.map((job) => {
                  const canCancel = job.status === "queued" || job.status === "running";
                  const canRetry = job.status === "failed" || job.status === "cancelled";
                  return (
                    <TableRow key={job.id}>
                      <TableCell className="max-w-72">
                        <JobCell job={job} />
                      </TableCell>
                      <TableCell className="text-on-surface-variant">
                        {job.owner_username ?? strings.admin.queue.system}
                      </TableCell>
                      <TableCell>
                        <Badge variant={statusVariant(job)} dot>
                          {statusLabel(job)}
                        </Badge>
                        {job.status === "failed" && job.error != null && (
                          <p
                            className="mt-1 max-w-48 truncate text-label-sm text-error"
                            title={job.error}
                          >
                            {job.error}
                          </p>
                        )}
                      </TableCell>
                      <TableCell>
                        <ProgressCell job={job} />
                      </TableCell>
                      <TableCell>
                        <AttemptsCell job={job} />
                      </TableCell>
                      <TableCell>
                        <TimingCell job={job} />
                      </TableCell>
                      <TableCell>
                        <div className="flex items-center justify-end gap-1">
                          <Button
                            variant="ghost"
                            size="icon"
                            aria-label={strings.admin.queue.history}
                            onClick={() => setHistoryJob(job)}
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
                })
              )}
            </TableBody>
          </Table>
        </div>

        {pages > 1 && (
          <div className="flex items-center justify-end gap-2">
            <span className="text-label-md text-on-surface-variant">
              {strings.admin.queue.pageOf(page, pages)}
            </span>
            <Button
              variant="outline"
              size="sm"
              disabled={page <= 1}
              onClick={() => setOffset((current) => Math.max(0, current - PAGE_SIZE))}
            >
              {strings.admin.queue.previous}
            </Button>
            <Button
              variant="outline"
              size="sm"
              disabled={page >= pages}
              onClick={() => setOffset((current) => current + PAGE_SIZE)}
            >
              {strings.admin.queue.next}
            </Button>
          </div>
        )}

        {actionError && (
          <p role="alert" className="text-label-md text-error">
            {strings.admin.queue.actionFailed}
          </p>
        )}
      </div>

      <Dialog
        open={historyJob != null}
        onOpenChange={(open) => {
          if (!open) setHistoryJob(null);
        }}
        title={strings.admin.queue.historyTitle}
        description={historyJob?.label}
        className="max-w-2xl"
      >
        {runs.isLoading ? (
          <Skeleton className="h-24 w-full rounded-lg" />
        ) : (runs.data ?? []).length === 0 ? (
          <p className="text-body-md text-on-surface-variant">{strings.admin.queue.historyEmpty}</p>
        ) : (
          <div className="overflow-x-auto">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>{strings.admin.queue.historyAttempt}</TableHead>
                <TableHead>{strings.admin.queue.status}</TableHead>
                <TableHead>{strings.admin.queue.historyStarted}</TableHead>
                <TableHead>{strings.admin.queue.historyDuration}</TableHead>
                  <TableHead>{strings.admin.queue.historyDetail}</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {(runs.data ?? []).map((run) => (
                  <RunRow key={run.id} run={run} />
                ))}
              </TableBody>
            </Table>
          </div>
        )}
      </Dialog>
    </AdminPageLayout>
  );
}
