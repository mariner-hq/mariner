import { strings } from "@/lib/strings";

/** The schedule dialog's frequency vocabulary — the select options and the
 *  row label share it, so they can never drift. */
export const INTERVAL_OPTIONS = [
  { value: "15", label: strings.admin.schedules.minutes15 },
  { value: "60", label: strings.admin.schedules.hour1 },
  { value: "360", label: strings.admin.schedules.hours6 },
  { value: "1440", label: strings.admin.schedules.daily },
] as const;

/** Default interval for a brand-new schedule (daily). */
export const DEFAULT_INTERVAL_MINUTES = 1440;

/** Human label for an interval value — the presets have copy; anything else
 *  (the server accepts any value ≥ 15) shows the raw number. */
export function intervalLabel(minutes: number): string {
  switch (minutes) {
    case 15:
      return strings.admin.schedules.minutes15;
    case 60:
      return strings.admin.schedules.hour1;
    case 360:
      return strings.admin.schedules.hours6;
    case 1440:
      return strings.admin.schedules.daily;
    default:
      return String(minutes);
  }
}
