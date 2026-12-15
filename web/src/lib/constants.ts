/** UI constants shared across screens; media-type and rating values mirror the backend domain values. */

import { strings } from "@/lib/strings";

export const MEDIA_TYPES = ["movie", "tv", "music"] as const;
export type MediaType = (typeof MEDIA_TYPES)[number];

/** Backend `LibraryType` values; the chip-row vocabulary shared by the setup wizard and admin form. */
export const LIBRARY_TYPES = ["movie", "tv", "music", "other"] as const;
export type LibraryType = (typeof LIBRARY_TYPES)[number];

export const LIBRARY_TYPE_LABELS: Record<LibraryType, string> = {
  movie: strings.libraryTypes.movie,
  tv: strings.libraryTypes.tv,
  music: strings.libraryTypes.music,
  other: strings.libraryTypes.other,
};

/** Guard a server-provided type string (the probe only guesses; unknown values fall back to movie). */
export function asLibraryType(value: string): LibraryType {
  return LIBRARY_TYPES.includes(value as LibraryType) ? (value as LibraryType) : "movie";
}

/** Media filter vocabulary (search tabs). The people tab is a client-side view of the same request as "all" — it never reaches the API as a `type` value. */
export type MediaFilter = "all" | MediaType | "people";

export function isMediaFilter(value: unknown): value is MediaFilter {
  return value === "all" || value === "people" || MEDIA_TYPES.some((type) => type === value);
}

export const VIEW_MODES = ["grid", "list"] as const;
export type ViewMode = (typeof VIEW_MODES)[number];

export function isViewMode(value: unknown): value is ViewMode {
  return VIEW_MODES.some((mode) => mode === value);
}

export const POSTER_ASPECTS: Record<MediaType, string> = {
  movie: "aspect-2/3",
  tv: "aspect-video",
  music: "aspect-square",
};

/** Derived from the item's TV/music markers (season_id / album_id) so no library lookup — and no fixture library ids — is needed. */
export function itemPosterAspect(item: { season_id?: string | null; album_id?: string | null }): string {
  if (item.season_id) return POSTER_ASPECTS.tv;
  if (item.album_id) return POSTER_ASPECTS.music;
  return POSTER_ASPECTS.movie;
}

/** Content ratings accepted by the backend. */
export const CONTENT_RATINGS = [
  "G",
  "PG",
  "PG-13",
  "R",
  "NC-17",
  "TV-Y",
  "TV-Y7",
  "TV-G",
  "TV-PG",
  "TV-14",
  "TV-MA",
] as const;

/** Dummy-art seed prefix — deterministic picsum URLs. */
export const ART_BASE_URL = "https://picsum.photos/seed";

/** Sentinel device id for local (browser) playback — never a real device row. Shared so "This Browser"
 *  can't drift between use-player, the cast dialog and the download dialog. */
export const BROWSER_DEVICE_ID = "dev-browser";

export const REQUEST_FILTERS = ["all", "pending", "fulfilled"] as const;
export type RequestFilter = (typeof REQUEST_FILTERS)[number];

export function isRequestFilter(value: unknown): value is RequestFilter {
  return typeof value === "string" && REQUEST_FILTERS.some((filter) => filter === value);
}

/** Shared input/Select/textarea styling — token utilities + cn() only. */
export const FIELD_INPUT_CLASSES =
  "min-h-11 w-full rounded-xl border border-outline-variant/60 bg-surface-container px-4 py-2.5 text-sm text-on-surface placeholder:text-on-surface-variant/75 focus:border-accent-sea-glass focus:outline-none";
