/**
 * UI constants shared across screens. Media-type and rating values mirror the
 * backend's domain values (see openapi/spec.json and docs/architecture.md).
 */

/** Media types used across the API surface (query filters, item cards). */
export const MEDIA_TYPES = ["movie", "tv", "music"] as const;
export type MediaType = (typeof MEDIA_TYPES)[number];

/** Library sort modes — the URL-validated vocabulary shared by the route's
 *  validateSearch, the hook comparators, and the page toolbar. One definition
 *  so the set can never drift between those three call sites. */
export const SORT_MODES = ["recent", "title", "year"] as const;
export type SortMode = (typeof SORT_MODES)[number];

/** Poster aspect ratios per media type (design-system.md §5). */
export const POSTER_ASPECTS: Record<MediaType, string> = {
  movie: "aspect-[2/3]",
  tv: "aspect-video",
  music: "aspect-square",
};

/** Content ratings recognized by the backend (UpdateUserRequest doc). */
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

/** Breakpoints used by the responsive grid (design-system.md §11). */
export const BREAKPOINTS = {
  mobile: 768,
  tablet: 1280,
} as const;

/** Dummy-art seed prefix — deterministic picsum URLs for the scaffolding run. */
export const ART_BASE_URL = "https://picsum.photos/seed";

/** Sentinel device id for local (browser) playback — never a real device row.
 *  Shared by use-player's initial state, the cast dialog, and the download
 *  dialog so "This Browser" can't drift between them. */
export const BROWSER_DEVICE_ID = "dev-browser";

/** Shared input/select/textarea styling — one definition for every form in
 *  the app (ADR-033: token utilities + cn() only). */
export const FIELD_INPUT_CLASSES =
  "w-full rounded-md border border-outline-variant bg-surface-container px-3 py-2.5 text-sm text-on-surface placeholder:text-on-surface-variant/60 focus:border-accent-sea-glass focus:outline-none";
