import { activeLocale, localizedLabel, strings } from "@/lib/strings";

/** `mm:ss` (or `h:mm:ss` past an hour). */
export function formatTime(totalSeconds: number): string {
  const s = Math.max(0, Math.floor(totalSeconds));
  const hours = Math.floor(s / 3600);
  const minutes = Math.floor((s % 3600) / 60);
  const seconds = s % 60;
  const mm = String(minutes).padStart(2, "0");
  const ss = String(seconds).padStart(2, "0");
  return hours > 0 ? `${hours}:${mm}:${ss}` : `${mm}:${ss}`;
}

/** Uptime/remaining-style label ("2d 4h"), unlike `formatTime`'s clock format. */
export function formatDuration(totalSeconds: number): string {
  const s = Math.max(0, Math.floor(totalSeconds));
  const days = Math.floor(s / 86_400);
  const hours = Math.floor((s % 86_400) / 3600);
  const minutes = Math.floor((s % 3600) / 60);
  const { day, hour } = strings.units;
  if (days > 0) return hours > 0 ? `${days}${day} ${hours}${hour}` : `${days}${day}`;
  return formatHoursMinutes(hours, minutes);
}

function formatHoursMinutes(hours: number, minutes: number): string {
  const { hour, minute } = strings.units;
  if (!hours) return `${minutes}${minute}`;
  return minutes ? `${hours}${hour} ${minutes}${minute}` : `${hours}${hour}`;
}

/** Human-readable byte size ("1.2 GB"). */
export function formatBytes(bytes: number): string {
  const units = ["byte", "kilobyte", "megabyte", "gigabyte", "terabyte"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const digits = value >= 10 || unit === 0 ? 0 : 1;
  // Keep the existing compact English symbols (Intl spells out "bytes").
  if (activeLocale === "en") return `${value.toFixed(digits)} ${["B", "KB", "MB", "GB", "TB"][unit]}`;
  return new Intl.NumberFormat(activeLocale, {
    style: "unit", unit: units[unit], unitDisplay: "short",
    maximumFractionDigits: digits, minimumFractionDigits: digits,
  }).format(value);
}

/** Locale-aware date via Intl — never hand-rolled. */
export function formatDate(unixSeconds: number, locale: string = activeLocale): string {
  return new Intl.DateTimeFormat(locale, { dateStyle: "medium" }).format(new Date(unixSeconds * 1000));
}

/** Absolute date and time via Intl — the honest choice for a status that does not tick. */
export function formatDateTime(unixSeconds: number, locale: string = activeLocale): string {
  return new Intl.DateTimeFormat(locale, {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(new Date(unixSeconds * 1000));
}

/** Relative time like "3h ago" or "in 2 days". `now` is injectable for tests.
 *  The sign matters: clamping future instants to "now" made unexpired
 *  downloads look expired immediately. */
export function formatRelativeTime(unixSeconds: number, locale: string = activeLocale, now = Date.now()): string {
  const delta = unixSeconds - now / 1000; // positive = future
  const magnitude = Math.abs(delta);
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  if (magnitude < 60) return rtf.format(Math.round(delta), "second");
  if (magnitude < 3600) return rtf.format(Math.round(delta / 60), "minute");
  if (magnitude < 86400) return rtf.format(Math.round(delta / 3600), "hour");
  if (magnitude < 604800) return rtf.format(Math.round(delta / 86400), "day");
  return rtf.format(Math.round(delta / 604800), "week");
}

/** The 90 s window is wider than the server's 60 s last-seen throttle, so an
 *  actively-used device never reads "1 minute ago". */
export function isActiveNow(unixSeconds: number, now = Date.now()): boolean {
  return now / 1000 - unixSeconds < 90;
}

/** Remaining watch time from runtime in minutes and watched fraction (0–1). */
export function formatRemaining(runtimeMinutes: number, progress: number): string {
  const total = Math.max(0, Math.round(runtimeMinutes * (1 - progress)));
  const hours = Math.floor(total / 60);
  const minutes = total % 60;
  return formatHoursMinutes(hours, minutes);
}

/** Localized genre label from the server's canonical key, falling back to the
 *  English label for open-tail genres with no translation yet. All-lowercase
 *  provider labels (e.g. "neo-noir") are title-cased for display. */
export function genreLabel(key: string, name: string): string {
  const fallback = name === name.toLowerCase() ? titleCase(name) : name;
  return localizedLabel(strings.genreNames, key, fallback);
}

export function crewRole(job: string): string {
  return localizedLabel(strings.crewRoles, job.trim().toLowerCase(), job);
}

/** Genres are stored lowercase server-side (for dedup + smart-playlist
 *  matching), so presentation title-cases them; known acronyms stay short. */
export function titleCase(value: string): string {
  return value
    .split(/\s+/)
    .filter(Boolean)
    .map((word) => (word.toLowerCase() === "tv" ? "TV" : word.charAt(0).toUpperCase() + word.slice(1).toLowerCase()))
    .join(" ");
}

export function extractYear(releaseDate: string | null | undefined): number | null {
  if (!releaseDate) return null;
  const match = /^(\d{4})/.exec(releaseDate.trim());
  return match ? Number(match[1]) : null;
}

const CODEC_LABELS: Record<string, string> = {
  h264: "H.264",
  avc1: "H.264",
  hevc: "H.265",
  h265: "H.265",
  mpeg4: "MPEG-4",
  vp9: "VP9",
  av1: "AV1",
  aac: "AAC",
  mp3: "MP3",
  ac3: "AC-3",
  eac3: "E-AC-3",
  dts: "DTS",
  flac: "FLAC",
  vorbis: "Vorbis",
  opus: "Opus",
  pcm: "PCM",
};
export function formatCodec(codec: string | null | undefined): string | null {
  if (!codec) return null;
  return CODEC_LABELS[codec.toLowerCase()] ?? codec.toUpperCase();
}

const PROVIDER_LABELS: Record<string, string> = {
  tmdb: "TMDb",
  itunes: "iTunes",
  tvmaze: "TVmaze",
  tvdb: "TVDB",
  musicbrainz: "MusicBrainz",
};
/** Only all-lowercase words get a leading capital, so "ahmed hassan" → "Ahmed
 *  Hassan" while "RZA" and "DiCaprio" stay as stored. */
export function capitalizeName(value: string): string {
  return value
    .split(/\s+/)
    .filter(Boolean)
    .map((word) => (word === word.toLowerCase() ? word.charAt(0).toUpperCase() + word.slice(1) : word))
    .join(" ");
}

export function formatProvider(provider: string | null | undefined): string | null {
  if (!provider) return null;
  return PROVIDER_LABELS[provider.toLowerCase()] ?? titleCase(provider);
}

/** Falls back to the raw code when the browser has no locale data. */
export function displayLanguage(code: string | null | undefined): string | null {
  if (!code) return null;
  try {
    return new Intl.DisplayNames([activeLocale], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}

export function displayRegion(code: string | null | undefined): string | null {
  if (!code) return null;
  const normalized = code.toUpperCase();
  try {
    return new Intl.DisplayNames([activeLocale], { type: "region" }).of(normalized) ?? normalized;
  } catch {
    return normalized;
  }
}

/** Conventional language→country mapping (en→GB, ar→SA, …). */
const LANGUAGE_COUNTRY: Record<string, string> = {
  en: "GB", fr: "FR", de: "DE", es: "ES", it: "IT", pt: "PT", nl: "NL",
  ru: "RU", uk: "UA", pl: "PL", cs: "CZ", sk: "SK", hu: "HU", ro: "RO",
  bg: "BG", el: "GR", tr: "TR", ar: "SA", he: "IL", fa: "IR", hi: "IN",
  bn: "BD", ur: "PK", ta: "IN", te: "IN", zh: "CN", ja: "JP", ko: "KR",
  th: "TH", vi: "VN", id: "ID", ms: "MY", sv: "SE", no: "NO", da: "DK",
  fi: "FI", is: "IS", et: "EE", lv: "LV", lt: "LT", sr: "RS", hr: "HR",
  sl: "SI", sq: "AL", mk: "MK", cy: "GB", ga: "IE",
};

export function languageFlag(code: string | null | undefined): string | null {
  if (!code) return null;
  const country = LANGUAGE_COUNTRY[code.toLowerCase()];
  if (!country) return null;
  return country
    .toUpperCase()
    .split("")
    .map((c) => String.fromCodePoint(0x1f1e6 + c.charCodeAt(0) - 65))
    .join("");
}

export function formatCurrency(value: number | null | undefined): string | null {
  if (value == null) return null;
  const compact = Math.abs(value) >= 1_000_000;
  return new Intl.NumberFormat(activeLocale, {
    style: "currency", currency: "USD", notation: compact ? "compact" : "standard",
    minimumFractionDigits: compact ? 1 : 0, maximumFractionDigits: compact ? 1 : 2,
  }).format(value);
}

/** Uppercased, or null when the path has no extension. */
export function fileExtension(path: string | null | undefined): string | null {
  if (!path) return null;
  const last = path.split("/").pop();
  const dot = last?.lastIndexOf(".");
  if (!last || !dot || dot <= 0) return null;
  return last.slice(dot + 1).toUpperCase();
}
