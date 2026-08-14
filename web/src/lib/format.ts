/** Formatting helpers (non-React utilities, ADR-033 §7). */

/** `mm:ss` (or `h:mm:ss` past an hour) for player times and durations. */
export function formatTime(totalSeconds: number): string {
  const s = Math.max(0, Math.floor(totalSeconds));
  const hours = Math.floor(s / 3600);
  const minutes = Math.floor((s % 3600) / 60);
  const seconds = s % 60;
  const mm = String(minutes).padStart(2, "0");
  const ss = String(seconds).padStart(2, "0");
  return hours > 0 ? `${hours}:${mm}:${ss}` : `${mm}:${ss}`;
}

/** Human-readable byte size ("1.2 GB"). Moved from lib/mock.ts — formatting
 *  utilities live here (ADR-033 §7), mock data lives in lib/mock.ts. */
export function formatBytes(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 10 || unit === 0 ? 0 : 1)} ${units[unit]}`;
}

/** Locale-aware date ("Aug 7, 2026") — ADR-033 §6: dates use Intl with a
 *  locale value, never hand-rolled or locale-less formatting. */
export function formatDate(unixSeconds: number, locale = "en"): string {
  return new Intl.DateTimeFormat(locale, { dateStyle: "medium" }).format(new Date(unixSeconds * 1000));
}

/** Relative time like "3h ago" — locale-aware (i18n-ready, ADR-033 §6).
 *  `now` is injectable so tests can pin the reference moment. */
export function formatRelativeTime(unixSeconds: number, locale = "en", now = Date.now()): string {
  const elapsed = Math.max(0, now / 1000 - unixSeconds);
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  if (elapsed < 60) return rtf.format(-Math.round(elapsed), "second");
  if (elapsed < 3600) return rtf.format(-Math.round(elapsed / 60), "minute");
  if (elapsed < 86400) return rtf.format(-Math.round(elapsed / 3600), "hour");
  if (elapsed < 604800) return rtf.format(-Math.round(elapsed / 86400), "day");
  return rtf.format(-Math.round(elapsed / 604800), "week");
}

/** Remaining watch time from runtime in minutes and watched fraction (0–1),
 *  e.g. "1h 12m" — the continue-watching card meta line (P3.3). */
export function formatRemaining(runtimeMinutes: number, progress: number): string {
  const total = Math.max(0, Math.round(runtimeMinutes * (1 - progress)));
  const hours = Math.floor(total / 60);
  const minutes = total % 60;
  if (hours > 0) return minutes > 0 ? `${hours}h ${minutes}m` : `${hours}h`;
  return `${minutes}m`;
}
