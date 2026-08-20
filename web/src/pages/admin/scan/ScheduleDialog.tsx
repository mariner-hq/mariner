import { useState } from "react";
import { AlertCircle, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Select } from "@/components/ui/Select";
import { Switch } from "@/components/ui/Switch";
import { useDeleteSchedule, useUpsertSchedule } from "@/hooks/use-library-schedules";
import { isApiError } from "@/lib/api";
import { formatDate } from "@/lib/format";
import { strings } from "@/lib/strings";
import {
  DEFAULT_INTERVAL_MINUTES,
  INTERVAL_OPTIONS,
} from "@/pages/admin/scan/schedule-options";
import type { components } from "@/types/api";

type ScanScheduleResponse = components["schemas"]["ScanScheduleResponse"];

/** Schedule editor for one library: interval presets + enabled switch.
 *  Save replaces the schedule (PUT); Remove deletes it when one exists.
 *  Footer order: destructive on the left, cancel + primary on the right. */
export function ScheduleDialog({
  libraryId,
  libraryName,
  schedule,
  onClose,
}: {
  libraryId: string;
  libraryName: string;
  schedule: ScanScheduleResponse | undefined;
  onClose: () => void;
}) {
  const upsert = useUpsertSchedule();
  const remove = useDeleteSchedule();
  const [intervalMinutes, setIntervalMinutes] = useState(String(schedule?.interval_minutes ?? DEFAULT_INTERVAL_MINUTES));
  const [enabled, setEnabled] = useState(schedule?.enabled ?? true);
  const [error, setError] = useState<string | null>(null);

  function save() {
    setError(null);
    upsert.mutate(
      { libraryId, body: { interval_minutes: Number(intervalMinutes), enabled } },
      {
        onSuccess: onClose,
        onError: (err) => setError(isApiError(err) ? err.message : strings.common.unknownError),
      },
    );
  }

  function removeSchedule() {
    setError(null);
    remove.mutate(libraryId, {
      onSuccess: onClose,
      onError: (err) => setError(isApiError(err) ? err.message : strings.common.unknownError),
    });
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      className="max-w-lg"
      title={libraryName ? `${strings.admin.schedules.title} — ${libraryName}` : strings.admin.schedules.title}
    >
      <div className="space-y-5">
        <div className="flex items-center justify-between gap-4">
          <span className="text-sm font-medium text-on-surface">{strings.admin.schedules.every}</span>
          <Select
            aria-label={strings.admin.schedules.every}
            value={intervalMinutes}
            onChange={(event) => setIntervalMinutes(event.target.value)}
            options={INTERVAL_OPTIONS}
            className="w-40"
          />
        </div>
        <div className="flex items-center justify-between gap-4">
          <span className="text-sm font-medium text-on-surface">{strings.admin.schedules.enabled}</span>
          <Switch checked={enabled} onCheckedChange={setEnabled} label={strings.admin.schedules.enabled} />
        </div>

        {schedule && (schedule.next_run_at != null || schedule.last_run_at != null) && (
          <dl className="space-y-1.5 rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3 text-xs text-on-surface-variant">
            {schedule.next_run_at != null && (
              <div className="flex justify-between gap-3">
                <dt>{strings.admin.schedules.nextRun}</dt>
                <dd className="text-on-surface">{formatDate(schedule.next_run_at)}</dd>
              </div>
            )}
            {schedule.last_run_at != null && (
              <div className="flex justify-between gap-3">
                <dt>{strings.admin.schedules.lastRun}</dt>
                <dd className="text-on-surface">{formatDate(schedule.last_run_at)}</dd>
              </div>
            )}
          </dl>
        )}

        {error && (
          <p role="alert" className="flex items-center gap-1.5 text-xs text-error">
            <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            {error}
          </p>
        )}

        <div className="flex items-center justify-between gap-3 border-t border-outline-variant/30 pt-4">
          {schedule ? (
            <Button variant="destructive" size="sm" className="gap-1.5" onClick={removeSchedule} disabled={remove.isPending}>
              <Trash2 className="h-4 w-4" aria-hidden="true" />
              {strings.admin.schedules.remove}
            </Button>
          ) : (
            <span />
          )}
          <div className="flex items-center gap-2">
            <Button variant="outline" onClick={onClose}>
              {strings.common.cancel}
            </Button>
            <Button variant="accent" onClick={save} disabled={upsert.isPending}>
              {strings.admin.schedules.save}
            </Button>
          </div>
        </div>
      </div>
    </Dialog>
  );
}
