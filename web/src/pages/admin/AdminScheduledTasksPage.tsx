import { useState, type ReactNode } from "react";
import { History, Play, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Input } from "@/components/ui/Input";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Select } from "@/components/ui/Select";
import { Switch } from "@/components/ui/Switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { isApiError } from "@/lib/api";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import { useLibraries } from "@/hooks/use-libraries";
import {
  useCreateScheduledTask,
  useDeleteScheduledTask,
  useJobKinds,
  useRunScheduledTask,
  useScheduledTasks,
  useTaskRuns,
  useUpdateScheduledTask,
} from "@/hooks/use-scheduled-tasks";
import type { components } from "@/types/api";

type ScheduledTask = components["schemas"]["ScheduledTaskResponse"];
type ScheduleSpec = components["schemas"]["ScheduleSpecDto"];

const pad = (n: number) => String(n).padStart(2, "0");

/** The scan kind is scoped to a library; other subject kinds to date use the
 *  free-text scope. Kept as a named constant so the two places that branch on
 *  it can never drift. */
const SCAN_KIND = "scan";

/** Short human description of a typed schedule. */
function describeSchedule(spec: ScheduleSpec): string {
  switch (spec.kind) {
    case "interval":
      return strings.admin.tasks.intervalEvery(spec.seconds);
    case "daily":
      return strings.admin.tasks.dailyAt(`${pad(spec.hour)}:${pad(spec.minute)}`);
    case "weekly":
      return strings.admin.tasks.weeklyAt(
        strings.admin.tasks.weekdays[spec.weekday] ?? "—",
        `${pad(spec.hour)}:${pad(spec.minute)}`,
      );
  }
}

/** Largest whole unit for the interval editor (days → hours → minutes) so the
 *  value the user sees matches the value they set. */
type IntervalUnit = "minutes" | "hours" | "days";
const UNIT_SECONDS: Record<IntervalUnit, number> = { minutes: 60, hours: 3600, days: 86400 };

function splitInterval(seconds: number): { amount: number; unit: IntervalUnit } {
  if (seconds % UNIT_SECONDS.days === 0) {
    return { amount: seconds / UNIT_SECONDS.days, unit: "days" };
  }
  if (seconds % UNIT_SECONDS.hours === 0) {
    return { amount: seconds / UNIT_SECONDS.hours, unit: "hours" };
  }
  return { amount: Math.max(1, Math.round(seconds / UNIT_SECONDS.minutes)), unit: "minutes" };
}

/** "HH:MM" for a native time input. */
const toTime = (hour: number, minute: number) => `${pad(hour)}:${pad(minute)}`;

/** Parse a native time input ("HH:MM"); bad input falls back to midnight. */
function fromTime(value: string): { hour: number; minute: number } {
  const [hour, minute] = value.split(":").map(Number);
  return {
    hour: Number.isFinite(hour) ? hour : 0,
    minute: Number.isFinite(minute) ? minute : 0,
  };
}

/** A labelled form field: the label stacks above its control with a comfortable
 *  gap (a bare inline `<label>` sat the text flush against the input). */
function Field({
  label,
  className,
  children,
}: {
  label: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <label className={cn("flex flex-col gap-2 text-xs text-on-surface-variant", className)}>
      <span>{label}</span>
      {children}
    </label>
  );
}

/** Interval row: a number plus a unit select, so the user never thinks in raw
 *  seconds. The backend floor (60 s) is applied as they type. */
function IntervalEditor({
  seconds,
  onChange,
}: {
  seconds: number;
  onChange: (next: ScheduleSpec) => void;
}) {
  const { amount, unit } = splitInterval(seconds);
  const emit = (nextAmount: number, nextUnit: IntervalUnit) =>
    onChange({
      kind: "interval",
      seconds: Math.max(60, Math.round(nextAmount) * UNIT_SECONDS[nextUnit]),
    });
  return (
    <div className="flex gap-3">
      <Field label={strings.admin.tasks.every} className="w-24 shrink-0">
        <Input
          type="number"
          min={1}
          value={amount}
          onChange={(event) => emit(Number(event.target.value) || 1, unit)}
        />
      </Field>
      <Field label={strings.admin.tasks.unit} className="min-w-0 flex-1">
        <Select
          value={unit}
          onChange={(event) => emit(amount, event.target.value as IntervalUnit)}
          options={[
            { value: "minutes", label: strings.admin.tasks.unitMinutes },
            { value: "hours", label: strings.admin.tasks.unitHours },
            { value: "days", label: strings.admin.tasks.unitDays },
          ]}
          className="w-full"
        />
      </Field>
    </div>
  );
}

/** Typed schedule editor shared by the create and edit dialogs. Each frequency
 *  shows only the fields it needs, with visible labels — "every day" is a time
 *  picker, not two unexplained number boxes. */
function ScheduleEditor({
  value,
  onChange,
}: {
  value: ScheduleSpec;
  onChange: (spec: ScheduleSpec) => void;
}) {
  const weekdayOptions = strings.admin.tasks.weekdays.map((label, index) => ({
    value: String(index),
    label,
  }));
  return (
    <div className="space-y-5">
      <Field label={strings.admin.tasks.repeats}>
        <Select
          id="schedule-kind"
          value={value.kind}
          onChange={(event) => {
            const kind = event.target.value;
            if (kind === "interval") onChange({ kind: "interval", seconds: 3600 });
            else if (kind === "daily") onChange({ kind: "daily", hour: 4, minute: 0 });
            else onChange({ kind: "weekly", weekday: 0, hour: 4, minute: 0 });
          }}
          options={[
            { value: "interval", label: strings.admin.tasks.repeatInterval },
            { value: "daily", label: strings.admin.tasks.repeatDaily },
            { value: "weekly", label: strings.admin.tasks.repeatWeekly },
          ]}
          className="w-full"
        />
      </Field>

      {value.kind === "interval" && (
        <IntervalEditor seconds={value.seconds} onChange={onChange} />
      )}

      {value.kind === "daily" && (
        <Field label={strings.admin.tasks.atTime}>
          <Input
            type="time"
            value={toTime(value.hour, value.minute)}
            onChange={(event) => {
              const { hour, minute } = fromTime(event.target.value);
              onChange({ kind: "daily", hour, minute });
            }}
          />
        </Field>
      )}

      {value.kind === "weekly" && (
        <div className="flex gap-3">
          <Field label={strings.admin.tasks.onWeekday} className="min-w-0 flex-1">
            <Select
              value={String(value.weekday)}
              onChange={(event) =>
                onChange({
                  kind: "weekly",
                  weekday: Number(event.target.value),
                  hour: value.hour,
                  minute: value.minute,
                })
              }
              options={weekdayOptions}
              className="w-full"
            />
          </Field>
          <Field label={strings.admin.tasks.atTime} className="min-w-0 flex-1">
            <Input
              type="time"
              value={toTime(value.hour, value.minute)}
              onChange={(event) => {
                const { hour, minute } = fromTime(event.target.value);
                onChange({ kind: "weekly", weekday: value.weekday, hour, minute });
              }}
            />
          </Field>
        </div>
      )}

      <p className="-mt-1 text-[11px] text-on-surface-variant">{strings.admin.tasks.timezoneNote}</p>
    </div>
  );
}

export function AdminScheduledTasksPage() {
  const { data: tasks = [], isPending, isError, refetch } = useScheduledTasks();
  const { data: kinds = [], isError: kindsError } = useJobKinds();
  const { data: libraries = [] } = useLibraries();
  const create = useCreateScheduledTask();
  const update = useUpdateScheduledTask();
  const run = useRunScheduledTask();
  const remove = useDeleteScheduledTask();

  const [creating, setCreating] = useState(false);
  const [createKind, setCreateKind] = useState("");
  const [createSubject, setCreateSubject] = useState("");
  const [createSchedule, setCreateSchedule] = useState<ScheduleSpec>({ kind: "interval", seconds: 3600 });
  const [editing, setEditing] = useState<ScheduledTask | null>(null);
  const [editSchedule, setEditSchedule] = useState<ScheduleSpec>({ kind: "interval", seconds: 3600 });
  const [historyTask, setHistoryTask] = useState<ScheduledTask | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ScheduledTask | null>(null);

  const selectedKind = kinds.find((kind) => kind.kind === createKind);
  const isScan = selectedKind?.kind === SCAN_KIND;
  // Page-level error for the inline actions; the create dialog owns its own
  // error so a failed add is shown inside the still-open modal, not behind it.
  const actionError = update.error ?? run.error ?? remove.error;

  const libraryName = (id: string) => libraries.find((l) => l.id === id)?.name ?? id;

  // Libraries that do not already have a scan task — the only valid subjects
  // for a new scan task.
  const scanSubjectsUsed = new Set(
    tasks.filter((task) => task.kind === SCAN_KIND).map((task) => task.subject),
  );
  const selectableLibraries = libraries.filter((library) => !scanSubjectsUsed.has(library.id));

  // Kinds that still have room for another task: a global kind may exist only
  // once, and a scan kind only once per library. Prevents offering a task the
  // backend would reject as a duplicate.
  const availableKinds = kinds.filter((kind) => {
    // Queue-only kinds have no default schedule and need a caller payload;
    // offering them here would create a task that fails on every tick.
    if (kind.queueable && kind.default_spec == null) return false;
    if (kind.kind === SCAN_KIND) return selectableLibraries.length > 0;
    if (kind.requires_subject) return true;
    return !tasks.some((task) => task.kind === kind.kind && task.subject === null);
  });

  const canSave =
    createKind.length > 0 &&
    (!selectedKind?.requires_subject ||
      (isScan
        ? selectableLibraries.some((library) => library.id === createSubject)
        : createSubject.trim().length > 0));

  function openCreate() {
    const first = availableKinds.at(0);
    setCreateKind(first?.kind ?? "");
    setCreateSubject(
      first?.kind === SCAN_KIND ? (selectableLibraries.at(0)?.id ?? "") : "",
    );
    setCreateSchedule(first?.default_spec ?? { kind: "interval", seconds: 3600 });
    setCreating(true);
  }

  function submitCreate() {
    create.mutate(
      {
        kind: createKind,
        subject: selectedKind?.requires_subject ? createSubject.trim() : null,
        schedule: createSchedule,
        enabled: true,
      },
      { onSuccess: () => setCreating(false) },
    );
  }

  return (
    <AdminPageLayout title={strings.admin.tasks.title} body={strings.admin.tasks.body}>
      {isPending ? (
        <PageSkeleton shape="table" />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : (
        <div className="space-y-4">
          <div className="flex items-center justify-end gap-3">
            {availableKinds.length === 0 && (
              <span className="text-xs text-on-surface-variant">{strings.admin.tasks.allScheduled}</span>
            )}
            <Button
              variant="accent"
              disabled={availableKinds.length === 0}
              onClick={openCreate}
            >
              {strings.admin.tasks.create}
            </Button>
          </div>
          {(actionError || kindsError) && (
            <p role="alert" className="text-sm text-error">
              {isApiError(actionError) ? actionError.message : strings.admin.tasks.error}
            </p>
          )}
          {tasks.length === 0 ? (
            <EmptyState title={strings.admin.tasks.empty} />
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>{strings.admin.tasks.kind}</TableHead>
                  <TableHead>{strings.admin.tasks.scope}</TableHead>
                  <TableHead>{strings.admin.tasks.schedule}</TableHead>
                  <TableHead>{strings.admin.tasks.lastRun}</TableHead>
                  <TableHead>{strings.admin.tasks.nextRun}</TableHead>
                  <TableHead>{strings.admin.tasks.enabled}</TableHead>
                  <TableHead className="text-right">{strings.admin.tasks.run}</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {tasks.map((task) => (
                  <TableRow key={task.id}>
                    <TableCell className="font-medium">
                      {kinds.find((kind) => kind.kind === task.kind)?.label ?? task.kind}
                    </TableCell>
                    <TableCell className="text-on-surface-variant">
                      {task.subject
                        ? task.kind === SCAN_KIND
                          ? libraryName(task.subject)
                          : task.subject
                        : strings.admin.tasks.global}
                    </TableCell>
                    <TableCell className="text-on-surface-variant">
                      <button
                        type="button"
                        className="text-left hover:text-on-surface"
                        onClick={() => {
                          setEditing(task);
                          setEditSchedule(task.schedule);
                        }}
                      >
                        {describeSchedule(task.schedule)}
                      </button>
                    </TableCell>
                    <TableCell>
                      {task.last_status ? (
                        <Badge
                          variant={
                            task.last_status === "failed"
                              ? "destructive"
                              : task.last_status === "succeeded"
                                ? "accent"
                                : "muted"
                          }
                        >
                          {task.last_status}
                        </Badge>
                      ) : (
                        <span className="text-on-surface-variant">—</span>
                      )}
                    </TableCell>
                    <TableCell className="text-on-surface-variant">
                      {task.next_run_at ? formatRelativeTime(task.next_run_at) : "—"}
                    </TableCell>
                    <TableCell>
                      <Switch
                        checked={task.enabled}
                        label={strings.admin.tasks.enabled}
                        onCheckedChange={(checked) =>
                          update.mutate({ id: task.id, schedule: task.schedule, enabled: checked })
                        }
                      />
                    </TableCell>
                    <TableCell className="text-right">
                      <div className="flex justify-end gap-1">
                        <Button
                          variant="ghost"
                          size="sm"
                          onClick={() => setHistoryTask(task)}
                          aria-label={strings.admin.tasks.history}
                        >
                          <History className="h-4 w-4" aria-hidden="true" />
                        </Button>
                        <Button
                          variant="ghost"
                          size="sm"
                          disabled={run.isPending}
                          onClick={() => run.mutate(task.id)}
                          aria-label={strings.admin.tasks.run}
                        >
                          <Play className="h-4 w-4" aria-hidden="true" />
                        </Button>
                        <Button
                          variant="ghost"
                          size="sm"
                          className="text-error"
                          onClick={() => setDeleteTarget(task)}
                          aria-label={strings.admin.tasks.remove}
                        >
                          <Trash2 className="h-4 w-4" aria-hidden="true" />
                        </Button>
                      </div>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </div>
      )}

      <Dialog
        open={creating}
        onOpenChange={setCreating}
        title={strings.admin.tasks.createTitle}
      >
        <div className="space-y-5">
          <Field label={strings.admin.tasks.kind}>
            <Select
              value={createKind}
              onChange={(event) => {
                const kind = availableKinds.find((k) => k.kind === event.target.value);
                setCreateKind(event.target.value);
                setCreateSubject(
                  kind?.kind === SCAN_KIND ? (selectableLibraries.at(0)?.id ?? "") : "",
                );
                setCreateSchedule(kind?.default_spec ?? { kind: "interval", seconds: 3600 });
              }}
              options={availableKinds.map((kind) => ({ value: kind.kind, label: kind.label }))}
              className="w-full"
            />
          </Field>
          {selectedKind?.requires_subject &&
            (isScan ? (
              <Field label={strings.admin.tasks.library}>
                <Select
                  value={createSubject}
                  onChange={(event) => setCreateSubject(event.target.value)}
                  options={selectableLibraries.map((library) => ({
                    value: library.id,
                    label: library.name,
                  }))}
                  className="w-full"
                />
              </Field>
            ) : (
              <Field label={strings.admin.tasks.scope}>
                <Input
                  value={createSubject}
                  onChange={(event) => setCreateSubject(event.target.value)}
                  placeholder={strings.admin.tasks.subjectPlaceholder}
                />
              </Field>
            ))}
          <div>
            <p className="mb-2 text-xs text-on-surface-variant">{strings.admin.tasks.schedule}</p>
            <ScheduleEditor value={createSchedule} onChange={setCreateSchedule} />
          </div>
          {create.error && (
            <p role="alert" className="text-sm text-error">
              {isApiError(create.error) ? create.error.message : strings.admin.tasks.error}
            </p>
          )}
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setCreating(false)}>
              {strings.admin.tasks.cancel}
            </Button>
            <Button
              variant="accent"
              disabled={create.isPending || !canSave}
              onClick={submitCreate}
            >
              {create.isPending ? strings.admin.tasks.saving : strings.admin.tasks.save}
            </Button>
          </div>
        </div>
      </Dialog>

      <Dialog
        open={editing !== null}
        onOpenChange={(open) => {
          if (!open) setEditing(null);
        }}
        title={strings.admin.tasks.editTitle}
      >
        <div className="space-y-5">
          <ScheduleEditor value={editSchedule} onChange={setEditSchedule} />
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setEditing(null)}>
              {strings.admin.tasks.cancel}
            </Button>
            <Button
              variant="accent"
              disabled={update.isPending}
              onClick={() => {
                if (!editing) return;
                update.mutate(
                  { id: editing.id, schedule: editSchedule, enabled: editing.enabled },
                  { onSuccess: () => setEditing(null) },
                );
              }}
            >
              {update.isPending ? strings.admin.tasks.saving : strings.admin.tasks.save}
            </Button>
          </div>
        </div>
      </Dialog>

      <Dialog
        open={historyTask !== null}
        onOpenChange={(open) => {
          if (!open) setHistoryTask(null);
        }}
        title={strings.admin.tasks.historyTitle}
      >
        <RunHistory taskId={historyTask?.id ?? null} />
      </Dialog>

      <Dialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={strings.admin.tasks.removeTitle}
        description={strings.admin.tasks.removeBody}
      >
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => setDeleteTarget(null)}>
            {strings.admin.tasks.cancel}
          </Button>
          <Button
            variant="destructive"
            disabled={remove.isPending}
            onClick={() => {
              if (!deleteTarget) return;
              remove.mutate(deleteTarget.id, { onSuccess: () => setDeleteTarget(null) });
            }}
          >
            {strings.admin.tasks.remove}
          </Button>
        </div>
      </Dialog>
    </AdminPageLayout>
  );
}

function RunHistory({ taskId }: { taskId: string | null }) {
  const { data: runs = [], isPending, isError } = useTaskRuns(taskId);
  if (isPending) {
    return <p className="text-sm text-on-surface-variant">{strings.profile.loading}</p>;
  }
  if (isError) {
    return <p className="text-sm text-error">{strings.admin.tasks.error}</p>;
  }
  if (runs.length === 0) {
    return <p className="text-sm text-on-surface-variant">{strings.admin.tasks.historyEmpty}</p>;
  }
  return (
    <ul className="max-h-dialog space-y-2 overflow-y-auto pr-1">
      {runs.map((entry) => (
        <li key={entry.id} className="rounded-lg border border-outline-variant/40 px-3 py-2">
          <div className="flex items-center justify-between gap-2">
            <Badge
                      variant={
                        entry.status === "failed"
                          ? "destructive"
                          : entry.status === "succeeded"
                            ? "accent"
                            : "muted"
                      }
                    >
                      {entry.status}
                    </Badge>
            <span className="text-xs text-on-surface-variant">
              {formatRelativeTime(entry.started_at)}
            </span>
          </div>
          {(entry.summary || entry.error) && (
            <p className="mt-1 text-xs text-on-surface-variant">{entry.error ?? entry.summary}</p>
          )}
        </li>
      ))}
    </ul>
  );
}
