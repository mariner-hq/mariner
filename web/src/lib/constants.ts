/**
 * UI constants shared across screens. Media-type and rating values mirror the
 * backend's domain values (see openapi/spec.json and docs/architecture.md).
 */

import { strings } from "@/lib/strings";

/** Media types used across the API surface (query filters, item cards). */
export const MEDIA_TYPES = ["movie", "tv", "music"] as const;
export type MediaType = (typeof MEDIA_TYPES)[number];

/** Library types (backend `LibraryType`: movie/tv/music/other) — the chip-row
 *  vocabulary shared by the setup wizard and the admin library form. */
export const LIBRARY_TYPES = ["movie", "tv", "music", "other"] as const;
export type LibraryType = (typeof LIBRARY_TYPES)[number];

/** Friendly chip labels per library type (i18n-ready). */
export const LIBRARY_TYPE_LABELS: Record<LibraryType, string> = {
  movie: strings.libraryTypes.movie,
  tv: strings.libraryTypes.tv,
  music: strings.libraryTypes.music,
  other: strings.libraryTypes.other,
};

/** Guard a server-provided type string against unknown values (the probe only
 *  guesses; unknown types fall back to movie). */
export function asLibraryType(value: string): LibraryType {
  return LIBRARY_TYPES.includes(value as LibraryType) ? (value as LibraryType) : "movie";
}

/** Media filter vocabulary (search tabs): "all", the media types, and the
 *  people tab. One definition so the URL validator, the hooks, and the page
 *  toolbar can never drift. The people tab is a client-side view of the same
 *  request as "all" — it never reaches the API as a `type` value. */
export type MediaFilter = "all" | MediaType | "people";

/** Narrow an unknown URL-search value to a media filter (: search
 *  params are validated at the boundary, not trusted). */
export function isMediaFilter(value: unknown): value is MediaFilter {
  return value === "all" || value === "people" || MEDIA_TYPES.some((type) => type === value);
}

/** Browse view modes — the URL-validated vocabulary shared by the library
 *  route and every browse surface that renders the view switcher. */
export const VIEW_MODES = ["grid", "list"] as const;
export type ViewMode = (typeof VIEW_MODES)[number];

/** Narrow an unknown URL-search value to a view mode. */
export function isViewMode(value: unknown): value is ViewMode {
  return VIEW_MODES.some((mode) => mode === value);
}

/** Poster aspect ratios per media type (design-system.md §5). */
export const POSTER_ASPECTS: Record<MediaType, string> = {
  movie: "aspect-2/3",
  tv: "aspect-video",
  music: "aspect-square",
};

/** Poster aspect for a media item, derived from its TV/music markers
 *  (season_id / album_id) so no library lookup — and no fixture library ids —
 *  is needed. Falls back to the movie (2:3) aspect. */
export function itemPosterAspect(item: { season_id?: string | null; album_id?: string | null }): string {
  if (item.season_id) return POSTER_ASPECTS.tv;
  if (item.album_id) return POSTER_ASPECTS.music;
  return POSTER_ASPECTS.movie;
}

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

/** Dummy-art seed prefix — deterministic picsum URLs. */
export const ART_BASE_URL = "https://picsum.photos/seed";

/** Sentinel device id for local (browser) playback — never a real device row.
 *  Shared by use-player's initial state, the cast dialog, and the download
 *  dialog so "This Browser" can't drift between them. */
export const BROWSER_DEVICE_ID = "dev-browser";

/** Request-inbox filter vocabulary — URL-validated on the admin requests route
 *  and consumed by the page's Tabs. */
export const REQUEST_FILTERS = ["all", "pending", "added", "declined", "exists"] as const;
export type RequestFilter = (typeof REQUEST_FILTERS)[number];

/** Narrow an unknown URL-search value to a request filter. */
export function isRequestFilter(value: unknown): value is RequestFilter {
  return typeof value === "string" && REQUEST_FILTERS.some((filter) => filter === value);
}

/** User request page tabs — URL-validated on the requests route. */
export const REQUEST_TABS = ["mine", "explore"] as const;
export type RequestTab = (typeof REQUEST_TABS)[number];

export function isRequestTab(value: unknown): value is RequestTab {
  return typeof value === "string" && REQUEST_TABS.some((tab) => tab === value);
}

/** Shared input/Select/textarea styling — one definition for every form in
 *  the app (: token utilities + cn() only). */
export const FIELD_INPUT_CLASSES =
  "w-full rounded-md border border-outline-variant bg-surface-container px-3 py-2.5 text-sm text-on-surface placeholder:text-on-surface-variant/60 focus:border-accent-sea-glass focus:outline-none";

/** Explore's type filter; "all" searches movies and TV in one request. */
export const REQUEST_MEDIA_TYPES = ["all", "movie", "tv"] as const;
export type RequestMediaTypeFilter = (typeof REQUEST_MEDIA_TYPES)[number];

export function isRequestMediaTypeFilter(value: unknown): value is RequestMediaTypeFilter {
  return (
    typeof value === "string" &&
    REQUEST_MEDIA_TYPES.some((mediaType) => mediaType === value)
  );
}
