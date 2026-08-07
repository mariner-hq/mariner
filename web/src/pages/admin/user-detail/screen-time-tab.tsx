import type { Dispatch, SetStateAction } from "react";
import { FIELD_INPUT_CLASSES as adminInputClasses } from "@/lib/constants";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface ScreenTimeTabProps {
  screenEnabled: boolean;
  setScreenEnabled: Dispatch<SetStateAction<boolean>>;
  dailyLimit: number;
  setDailyLimit: Dispatch<SetStateAction<number>>;
  windowStart: string;
  setWindowStart: Dispatch<SetStateAction<string>>;
  windowEnd: string;
  setWindowEnd: Dispatch<SetStateAction<string>>;
}

/** Screen-time tab — daily limit and allowed viewing window. */
export function ScreenTimeTab({
  screenEnabled,
  setScreenEnabled,
  dailyLimit,
  setDailyLimit,
  windowStart,
  setWindowStart,
  windowEnd,
  setWindowEnd,
}: ScreenTimeTabProps) {
  return (
    <section className="space-y-5" aria-label={strings.admin.users.screenTime}>
      <div className="flex items-center justify-between rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3">
        <span className="text-sm font-medium text-on-surface">{strings.admin.users.screenEnabled}</span>
        <Switch checked={screenEnabled} onCheckedChange={setScreenEnabled} label={strings.admin.users.screenEnabled} />
      </div>
      <div className={cn("space-y-5", !screenEnabled && "pointer-events-none opacity-50")}>
        <div className="space-y-2">
          <label htmlFor="daily-limit" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
            {strings.admin.users.dailyLimit}
          </label>
          <Select
            id="daily-limit"
            disabled={!screenEnabled}
            value={String(dailyLimit)}
            onChange={(event) => setDailyLimit(Number(event.target.value))}
            options={[
              // 0 = no limit — must be an option or a seeded 0 renders the
              // controlled select blank (real server shape at the swap too).
              { value: "0", label: strings.admin.users.noLimit },
              ...[60, 120, 180, 240].map((minutes) => ({ value: String(minutes), label: strings.admin.users.hours(minutes / 60) })),
            ]}
          />
        </div>
        <div className="flex items-end gap-3">
          <div className="flex-1 space-y-2">
            <label htmlFor="window-start" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
              {strings.admin.users.windowStart}
            </label>
            <input
              id="window-start"
              type="time"
              disabled={!screenEnabled}
              value={windowStart}
              onChange={(event) => setWindowStart(event.target.value)}
              className={cn(adminInputClasses, "py-2", !screenEnabled && "disabled:opacity-50")}
            />
          </div>
          <div className="flex-1 space-y-2">
            <label htmlFor="window-end" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
              {strings.admin.users.windowEnd}
            </label>
            <input
              id="window-end"
              type="time"
              disabled={!screenEnabled}
              value={windowEnd}
              onChange={(event) => setWindowEnd(event.target.value)}
              className={cn(adminInputClasses, "py-2", !screenEnabled && "disabled:opacity-50")}
            />
          </div>
        </div>
      </div>
    </section>
  );
}
