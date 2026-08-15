/**
 * Centralized TanStack Query keys (ADR-033 §4): one module, exported helpers
 * per domain surface so invalidation can never drift from the hooks that
 * created the entries. The `["auth", "me"]` pattern from use-auth is the
 * model every domain follows.
 */

export const authKeys = {
  me: ["auth", "me"] as const,
  /** First-run probe: true while no account exists yet. */
  registrationOpen: ["auth", "registration-open"] as const,
};

export const libraryKeys = {
  all: ["libraries"] as const,
  detail: (id: string) => ["libraries", id] as const,
  /** Items of one library, keyed by sort mode. */
  items: (id: string, sort: string) => ["libraries", id, "items", sort] as const,
  /** Shows of a TV library, keyed by sort mode — the library page's TV grid.
   *  Kept under the `libraries` prefix so scan-completion invalidations
   *  (`libraryKeys.all` / `libraryKeys.detail`) reach it. */
  shows: (id: string, sort: string) => ["libraries", id, "shows", sort] as const,
  /** Media folders detected for first-run/import flows. */
  detectedFolders: ["libraries", "detected-folders"] as const,
};

export const itemKeys = {
  detail: (id: string) => ["items", id] as const,
  search: (query: string) => ["search", query] as const,
  favorites: ["favorites"] as const,
  continueWatching: ["playback", "continue-watching"] as const,
  /** Probed technical data (resolution, codecs, duration) — probe info. */
  technicalInfo: (id: string) => ["items", id, "technical-info"] as const,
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
  credits: (id: string) => ["people", id, "credits"] as const,
};

export const genreKeys = {
  detail: (id: string) => ["genres", id] as const,
  items: (id: string, limit: number) => ["genres", id, "items", limit] as const,
};

/** Home-screen row queries — kept off `itemKeys.detail` so the fixture rows
 *  can never collide with a real item id. */
export const homeKeys = {
  latestAdditions: ["home", "latest-additions"] as const,
};

export const collectionKeys = {
  all: ["collections"] as const,
  detail: (id: string) => ["collections", id] as const,
  items: (id: string) => ["collections", id, "items"] as const,
};

export const smartPlaylistKeys = {
  all: ["smart-playlists"] as const,
  detail: (id: string) => ["smart-playlists", id] as const,
  items: (id: string) => ["smart-playlists", id, "items"] as const,
};

export const activityKeys = {
  feed: ["activity", "feed"] as const,
  presence: ["activity", "presence"] as const,
};

export const downloadKeys = {
  all: ["downloads"] as const,
  options: ["downloads", "options"] as const,
};

export const partyKeys = {
  context: ["party", "context"] as const,
  remote: ["party", "remote"] as const,
};

export const playerKeys = {
  context: ["player", "context"] as const,
};

export const adminUserKeys = {
  all: ["admin", "users"] as const,
  detail: (id: string) => ["admin", "users", id] as const,
  settings: (id: string) => ["admin", "users", id, "settings"] as const,
};

export const adminLibraryKeys = {
  all: ["admin", "libraries"] as const,
  schedules: ["admin", "libraries", "schedules"] as const,
  scan: ["admin", "scan"] as const,
  storage: ["admin", "storage"] as const,
  duplicates: ["admin", "duplicates"] as const,
  backups: ["admin", "backups"] as const,
};

export const adminSettingKeys = {
  webhooks: ["admin", "webhooks"] as const,
  devices: ["admin", "devices"] as const,
  health: ["admin", "health"] as const,
  requests: ["admin", "requests"] as const,
  shareTokens: ["admin", "share-tokens"] as const,
};

export const metaKeys = {
  roadmap: ["roadmap"] as const,
};

export const guestKeys = {
  items: ["guest", "items"] as const,
  requestItem: ["guest", "request-item"] as const,
};
