import { useState } from "react";
import { Check, Loader2, Play, ScanSearch } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { useAdminLibraries, useLibrarySchedules, useScanState } from "@/hooks/use-admin-libraries";
import type { LibrarySchedule } from "@/lib/mock";
import { strings } from "@/lib/strings";

/** Scan scheduling + live progress (11 scan schedule & progress). */
export function AdminScanPage() {
  const { data: libraries } = useAdminLibraries();
  const { data: scanState } = useScanState();
  const { data: initialSchedules } = useLibrarySchedules();
  const [schedules, setSchedules] = useState<LibrarySchedule[]>(initialSchedules);
  const [scanning, setScanning] = useState(false);
  const [percent, setPercent] = useState(scanState.percent);
  const [processed, setProcessed] = useState(scanState.processed);

  function runScan() {
    if (scanning) return;
    setScanning(true);
    setPercent(0);
    setProcessed(0);
    const interval = window.setInterval(() => {
      setPercent((value) => {
        if (value >= 100) {
          window.clearInterval(interval);
          setScanning(false);
          return 100;
        }
        return value + 5;
      });
      setProcessed((value) => Math.min(scanState.total, value + 6));
    }, 400);
  }

  function updateSchedule(libraryId: string, patch: Partial<LibrarySchedule>) {
    setSchedules((current) => current.map((schedule) => (schedule.libraryId === libraryId ? { ...schedule, ...patch } : schedule)));
  }

  const stepState = (step: number): "done" | "active" | "pending" => {
    if (percent >= step * 34) return "done";
    if (percent >= (step - 1) * 34) return "active";
    return "pending";
  };

  return (
    <AdminPageLayout title={strings.admin.scan.title} body={strings.admin.overview.scanBody}>
      <div className="grid gap-6 lg:grid-cols-2">
        <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
          <h2 className="flex items-center justify-between text-headline-md font-headline-md text-on-surface">
            {strings.admin.scan.title}
            <Button variant="accent" size="sm" onClick={runScan} disabled={scanning} className="gap-2">
              {scanning ? <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" /> : <Play className="h-4 w-4 fill-current" aria-hidden="true" />}
              {scanning ? strings.admin.scan.running : strings.admin.scan.runNow}
            </Button>
          </h2>

          <div className="mt-5">
            <div className="flex items-baseline justify-between">
              <p className="text-sm font-medium text-on-surface">{strings.admin.scan.scanning}</p>
              <p className="text-numeral-data text-accent-sea-glass">{percent}%</p>
            </div>
            <Progress value={percent} className="mt-2 h-2" />
            <p className="mt-2 text-label-md text-on-surface-variant">
              {strings.admin.scan.located(scanState.located)} · {strings.admin.scan.processed(processed, scanState.total)}
            </p>
            <ul className="mt-4 space-y-2">
              {[
                strings.admin.scan.steps.find,
                strings.admin.scan.steps.extract,
                strings.admin.scan.steps.posters,
                strings.admin.scan.steps.waiting,
              ].map((step, index) => {
                const state = stepState(index + 1);
                return (
                  <li key={step} className="flex items-center gap-2 text-sm">
                    {state === "done" && <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />}
                    {state === "active" && <Loader2 className="h-4 w-4 animate-spin text-accent-sea-glass" aria-hidden="true" />}
                    {state === "pending" && <span className="h-4 w-4 rounded-full border border-outline-variant" aria-hidden="true" />}
                    <span className={cn(state === "pending" ? "text-on-surface-variant/60" : "text-on-surface-variant")}>{step}</span>
                  </li>
                );
              })}
            </ul>
          </div>
        </section>

        <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
          <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
            <ScanSearch className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
            {strings.admin.scan.scheduleTitle}
          </h2>
          <ul className="mt-4 space-y-4">
            {schedules.map((schedule) => {
              const library = libraries.find((entry) => entry.id === schedule.libraryId);
              if (!library) return null;
              return (
                <li key={schedule.libraryId} className="flex flex-wrap items-center gap-3 border-b border-outline-variant/20 pb-4 last:border-0">
                  <span className="w-24 shrink-0 text-sm font-medium text-on-surface">{library.name}</span>
                  <Switch checked={schedule.enabled} onCheckedChange={(value) => updateSchedule(schedule.libraryId, { enabled: value })} label={library.name} />
                  <Select
                    aria-label={`${library.name} ${strings.admin.scan.frequency}`}
                    value={schedule.frequency}
                    onChange={(event) => updateSchedule(schedule.libraryId, { frequency: event.target.value as LibrarySchedule["frequency"] })}
                    options={[
                      { value: "daily", label: strings.admin.scan.daily },
                      { value: "weekly", label: strings.admin.scan.weekly },
                      { value: "manual", label: strings.admin.scan.manual },
                    ]}
                    className="ml-auto"
                  />
                  <input
                    type="time"
                    aria-label={`${library.name} ${strings.admin.scan.at}`}
                    value={schedule.time}
                    disabled={!schedule.enabled || schedule.frequency === "manual"}
                    onChange={(event) => updateSchedule(schedule.libraryId, { time: event.target.value })}
                    className="rounded-md border border-outline-variant bg-surface-container px-3 py-2 text-sm text-on-surface focus:border-accent-sea-glass focus:outline-none disabled:opacity-50"
                  />
                </li>
              );
            })}
          </ul>
        </section>
      </div>
    </AdminPageLayout>
  );
}
