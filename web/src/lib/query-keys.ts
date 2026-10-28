/**
 * Centralized TanStack Query keys: one module, exported helpers
 * per domain surface so invalidation can never drift from the hooks that
 * created the entries. The `["auth", "me"]` pattern from use-auth is the
 * model every domain follows.
 */

import type { FilterParams } from "@/lib/browse-model";

export const authKeys = {
  me: ["auth", "me"] as const,
  /** First-run probe: true while no account exists yet. */
  registrationOpen: ["auth", "registration-open"] as const,
};

export const libraryKeys = {
  all: ["libraries"] as const,
  detail: (id: string) => ["libraries", id] as const,
  /** Items of one library, keyed by sort mode. */
  /** Media folders detected for first-run/import flows. Keyed by the
   *  optional probe path (the library form passes the typed folder so
   *  suggestions follow it); the setup wizard uses the unkeyed default. */
  detectedFolders: (path?: string) => ["libraries", "detected-folders", path ?? ""] as const,
};

/** Compound browse queries — one key per scope + sort + filter combination,
 *  so changing either is a fresh cache entry (never a stale page).
 *
 *  `scope`/`favoritesScope` are the *prefixes* mutations invalidate: every
 *  listing surface reads through these keys, so a write that changes what a
 *  grid contains must invalidate the scope, never a legacy per-endpoint key. */
export const browseKeys = {
  all: ["browse"] as const,
  scope: (kind: string, id: string) => ["browse", kind, id] as const,
  favoritesScope: () => ["browse", "favorites"] as const,
  entries: (kind: string, id: string, sort: string, filters: FilterParams) =>
    [...browseKeys.scope(kind, id), sort, filters] as const,
  favorites: (sort: string, filters: FilterParams) =>
    [...browseKeys.favoritesScope(), sort, filters] as const,
};

export const itemKeys = {
  detail: (id: string) => ["items", id] as const,
  search: (query: string) => ["search", query] as const,
  continueWatching: ["playback", "continue-watching"] as const,
  /** Probed technical data (resolution, codecs, duration) — probe info. */
  technicalInfo: (id: string) => ["items", id, "technical-info"] as const,
  /** Artwork variants (posters/backdrops/stills) — the art picker's grid. */
  images: (id: string) => ["items", id, "images"] as const,
  /** Raw provider metadata + manual overrides — the metadata editor. */
  metadata: (id: string) => ["items", id, "metadata"] as const,
};

export const subtitleKeys = {
  /** Discoverable subtitle tracks for one media item. */
  list: (id: string) => ["items", id, "subtitles"] as const,
};

export const showKeys = {
  detail: (id: string) => ["shows", id] as const,
  /** A season with its parent show (season detail page). */
  seasonDetail: (id: string) => ["seasons", id] as const,
  /** Episodes of one season (paginated endpoint). */
  seasonItems: (seasonId: string) => ["seasons", seasonId, "items"] as const,
  /** Other shows in one library — the show/episode "More like this" row. */
  related: (libraryId: string) => ["shows", "related", libraryId] as const,
};

export const personKeys = {
  detail: (id: string) => ["people", id] as const,
  /** The people list, keyed by its sort and role filter. */
  list: (sort: string, roles: readonly string[]) => ["people", "list", sort, roles] as const,
  /** People-search options for the filter picker, keyed by the query term. */
  search: (query: string) => ["people", "search", query] as const,
};

export const genreKeys = {
  detail: (id: string) => ["genres", id] as const,
  items: (id: string, limit: number) => ["genres", id, "items", limit] as const,
  list: ["genres", "list"] as const,
};

/** Home-screen row queries — kept off `itemKeys.detail` so the fixture rows
 *  can never collide with a real item id. */
export const homeKeys = {
  /** The home feed — one request carrying every home section (featured,
   *  continue-watching, favorites, per-library recent additions). */
  feed: ["home", "feed"] as const,
};

export const collectionKeys = {
  all: ["collections"] as const,
  detail: (id: string) => ["collections", id] as const,
  items: (id: string) => ["collections", id, "items"] as const,
};

export const smartPlaylistKeys = {
  /** Invalidation root — also the prefix every detail/items key shares. */
  all: ["smart-playlists"] as const,
  /** The owner's playlist list (its own key, so the preview cannot be
   *  invalidated with it). */
  list: ["smart-playlists", "list"] as const,
  detail: (id: string) => ["smart-playlists", "detail", id] as const,
  items: (id: string) => ["smart-playlists", "detail", id, "items"] as const,
  /** The builder's live match count, keyed by the draft filter + sorts as
   *  values (no stringified blob). */
  preview: (filter: unknown, sorts: readonly string[]) =>
    ["smart-playlist-preview", filter, sorts] as const,
};

export const activityKeys = {
  feed: ["activity", "feed"] as const,
  /** The admin overview's real recent-activity list — its own root so it
   *  can never collide with the mock `feed` rows the bell/activity page
   *  render. Keyed by limit: different page sizes are separate cache entries
   *  and must never share one payload. */
  recent: (limit: number) => ["activity", "recent", limit] as const,
};

export const downloadKeys = {
  all: ["downloads"] as const,
  /** Available quality tiers for one item (source-aware). */
  tiers: (itemId: string) => ["downloads", "tiers", itemId] as const,
};

export const partyKeys = {
  remote: ["party", "remote"] as const,
  /** Visible parties (nav dropdown + item-page join affordance). */
  lists: ["party", "list"] as const,
  detail: (id: string) => ["party", "detail", id] as const,
  /** The room's chat ring — written by SSE appends + reconnect backfill,
   *  never fetched (the detail carries `recent_chat`). Kept OUT of the detail
   *  key so message volume never churns the seat/transport row. */
  chat: (id: string) => ["party", "chat", id] as const,
};

export const playerKeys = {
  /** HLS session per item + start position — stale immediately: sessions
   *  expire server-side, so reopening the player must always mint a fresh
   *  one, and a far seek re-mints at the new position (new key). */
  hls: (itemId: string, startSeconds: number | null) =>
    ["player", itemId, "hls", startSeconds ?? "pending"] as const,
  subtitles: (itemId: string) => ["player", itemId, "subtitles"] as const,
  trickplay: (itemId: string) => ["player", itemId, "trickplay"] as const,
  markers: (itemId: string) => ["player", itemId, "markers"] as const,
  nextUp: (itemId: string) => ["player", itemId, "next-up"] as const,
  playbackState: (itemId: string) => ["player", itemId, "playback-state"] as const,
};

export const adminUserKeys = {
  all: ["admin", "users"] as const,
  detail: (id: string) => ["admin", "users", id] as const,
  settings: (id: string) => ["admin", "users", id, "settings"] as const,
};

// ── Admin — real endpoints (the admin panel's live data surfaces) ──────────

/** Server identity + counters (admin overview). */
export const systemKeys = {
  info: ["system", "info"] as const,
  storage: ["system", "storage"] as const,
};

/** Session list + revocation (admin Devices page). */
export const sessionKeys = {
  all: ["sessions"] as const,
};

/** Client devices (self + admin); mutations invalidate the relevant root. */
export const deviceKeys = {
  own: ["me", "devices"] as const,
  all: ["devices"] as const,
};

/** Scheduled tasks (admin) — list, per-task runs, and the kind registry. */
export const scheduledTaskKeys = {
  all: ["admin", "scheduled-tasks"] as const,
  runs: (id: string) => ["admin", "scheduled-tasks", id, "runs"] as const,
  kinds: ["admin", "job-kinds"] as const,
};

/** Runtime settings snapshot (admin Settings page). */
export const settingKeys = {
  all: ["settings"] as const,
};

/** Database backups (admin Backups page). */
export const backupKeys = {
  all: ["backups"] as const,
};

/** Duplicate groups (admin Duplicates page). */
export const duplicateKeys = {
  all: ["duplicates"] as const,
  resolved: ["duplicates", "resolved"] as const,
};

/** Media health report (admin Health page). */
export const healthKeys = {
  all: ["health"] as const,
  /** Configured match-provider names for the manual-resolve modal. */
  providers: ["health", "providers"] as const,
  /** One page of the unified needs-review list, keyed by column + page. */
  needsReview: (type: "movie" | "tv", page: number) => ["health", "needs-review", type, page] as const,
};

/** Admin download list (admin Storage page). */
export const adminDownloadKeys = {
  all: ["admin", "downloads"] as const,
};

/** Per-user watch stats (user-detail Stats tab). */
export const userStatsKeys = {
  detail: (id: string) => ["users", id, "stats"] as const,
};

/** The caller's own profile data: preferences, devices, and stats.
 *  The profile record itself rides `authKeys.me`. */
export const profileKeys = {
  all: ["profile"] as const,
  preferences: ["profile", "preferences"] as const,
  sessions: ["profile", "sessions"] as const,
  stats: ["profile", "stats"] as const,
};

/** Trickplay worker-pool status per library (admin Scan page chip). */
export const trickplayKeys = {
  status: (libraryId: string) => ["trickplay-status", libraryId] as const,
};

/** Webhook configs + test delivery (admin Webhooks page). */
export const webhookKeys = {
  all: ["webhooks"] as const,
};

/** Share tokens (admin Shares page). */
export const shareTokenKeys = {
  all: ["share-tokens"] as const,
  /** Title-sorted items of one library for the create-share item picker —
   *  its own root: the picker stores a bare `ItemSummary[]`, which must never
   *  collide with the grid's paginated `libraryKeys.items` entries. */
  items: (libraryId: string) => ["share-tokens", "items", libraryId] as const,
};

/** Media requests — the user's inbox, provider search/preview, and admin queue. */
export const requestKeys = {
  all: ["requests"] as const,
  /** Provider meta-search, keyed by media type + submitted query. */
  search: (mediaType: string, query: string) =>
    ["requests", "search", mediaType, query] as const,
  /** One selected candidate's server-fetched snapshot. */
  preview: (provider: string, providerId: string, mediaType: string) =>
    ["requests", "preview", provider, providerId, mediaType] as const,
  /** The caller's own requests, paginated. */
  mine: (page: number) => ["requests", "mine", page] as const,
  /** Invalidation prefix for every page of the caller's inbox. */
  mineAll: ["requests", "mine"] as const,
  /** The admin inbox, keyed by status filter + page. */
  admin: (filter: string, page: number) =>
    ["requests", "admin", filter, page] as const,
  /** Invalidation prefix for every admin inbox page + the pending badge. */
  adminAll: ["requests", "admin"] as const,
  /** The admin rail badge — the inbox list response carries pending_count. */
  pendingCount: ["requests", "admin", "pending-count"] as const,
};

export const metaKeys = {
  roadmap: ["roadmap"] as const,
};

export const guestKeys = {
  /** The token's resolved scope (library / item / server). */
  scope: (token: string) => ["guest", "scope", token] as const,
  /** A page of a shared library's items (`libraryId` selects the library for
   *  server-scoped tokens; empty for library tokens). `q` is the title search. */
  libraryItems: (token: string, libraryId: string, q: string) =>
    ["guest", "items", token, libraryId, q] as const,
  /** One item's detail through a token. */
  item: (token: string, id: string) => ["guest", "item", token, id] as const,
  /** One show's detail (with seasons) through a token. */
  show: (token: string, id: string) => ["guest", "show", token, id] as const,
  /** A season's episodes through a token. */
  seasonItems: (token: string, id: string) => ["guest", "season-items", token, id] as const,
  /** An item's subtitle tracks through a token. */
  subtitles: (token: string, id: string) => ["guest", "subtitles", token, id] as const,
  /** Cached probe data for a guest item. */
  technicalInfo: (token: string, id: string) =>
    ["guest", "technical-info", token, id] as const,
  /** A guest HLS session for an item at an anchor. */
  hls: (token: string, id: string, startSeconds: number) =>
    ["guest", "hls", token, id, startSeconds] as const,
};

