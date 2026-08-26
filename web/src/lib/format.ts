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

/** Human-duration label for server uptime — "3h 12m", "2d 4h", "45m", "0m".
 *  `formatTime` is player-oriented (mm:ss); this is the admin overview's
 *  readable uptime. */
export function formatDuration(totalSeconds: number): string {
  const s = Math.max(0, Math.floor(totalSeconds));
  const days = Math.floor(s / 86_400);
  const hours = Math.floor((s % 86_400) / 3600);
  const minutes = Math.floor((s % 3600) / 60);
  if (days > 0) return hours > 0 ? `${days}d ${hours}h` : `${days}d`;
  if (hours > 0) return minutes > 0 ? `${hours}h ${minutes}m` : `${hours}h`;
  return `${minutes}m`;
}

/** Human-readable byte size ("1.2 GB"). */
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
 *  e.g. "1h 12m". */
export function formatRemaining(runtimeMinutes: number, progress: number): string {
  const total = Math.max(0, Math.round(runtimeMinutes * (1 - progress)));
  const hours = Math.floor(total / 60);
  const minutes = total % 60;
  if (hours > 0) return minutes > 0 ? `${hours}h ${minutes}m` : `${hours}h`;
  return `${minutes}m`;
}

/** Title-case a string for display ("action" → "Action", "science fiction" →
 *  "Science Fiction"). Genre names are stored lowercase server-side (enrichment
 *  normalizes them for dedup + smart-playlist matching), so presentation
 *  title-cases them. Known all-caps acronyms stay capitalized. */
export function titleCase(value: string): string {
  return value
    .split(/\s+/)
    .filter(Boolean)
    .map((word) => (word.toLowerCase() === "tv" ? "TV" : word.charAt(0).toUpperCase() + word.slice(1).toLowerCase()))
    .join(" ");
}

/** Year from a release date ("2015-06-01" → 2015); null when unparsable. */
export function extractYear(releaseDate: string | null | undefined): number | null {
  if (!releaseDate) return null;
  const match = /^(\d{4})/.exec(releaseDate.trim());
  return match ? Number(match[1]) : null;
}

/** Human-readable codec label ("h264" → "H.264", "aac" → "AAC"). */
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

/** Human-readable metadata-provider label ("tmdb" → "TMDb"). */
const PROVIDER_LABELS: Record<string, string> = {
  tmdb: "TMDb",
  itunes: "iTunes",
  tvmaze: "TVmaze",
  tvdb: "TVDB",
  musicbrainz: "MusicBrainz",
};
/** Capitalise a person's name without mangling acronyms or mixed case — only
 *  all-lowercase words get a leading capital, so "ahmed hassan" → "Ahmed
 *  Hassan" while "RZA" and "DiCaprio" stay as stored (the naive titleCase
 *  was dropped in M2 for exactly this reason). */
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

/** "en" → "English" via the browser's locale data (i18n-ready, ADR-033 §6);
 *  falls back to the raw code when the browser doesn't know it. */
export function displayLanguage(code: string | null | undefined): string | null {
  if (!code) return null;
  try {
    return new Intl.DisplayNames(["en"], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}

/** "us" → "United States" (region codes are uppercased for the API). */
export function displayRegion(code: string | null | undefined): string | null {
  if (!code) return null;
  const normalized = code.toUpperCase();
  try {
    return new Intl.DisplayNames(["en"], { type: "region" }).of(normalized) ?? normalized;
  } catch {
    return normalized;
  }
}

/** Compact money label: "$250.0M", "$12,345". */
export function formatCurrency(value: number | null | undefined): string | null {
  if (value == null) return null;
  if (Math.abs(value) >= 1_000_000) return `$${(value / 1_000_000).toFixed(1)}M`;
  return `$${value.toLocaleString()}`;
}

/** File extension of a media path ("/media/movies/foo.mkv" → "MKV"). */
export function fileExtension(path: string | null | undefined): string | null {
  if (!path) return null;
  const last = path.split("/").pop();
  const dot = last?.lastIndexOf(".");
  if (!last || !dot || dot <= 0) return null;
  return last.slice(dot + 1).toUpperCase();
}
