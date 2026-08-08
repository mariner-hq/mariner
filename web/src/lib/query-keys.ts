/**
 * Centralized TanStack Query keys (ADR-033 §4): one module, exported helpers
 * per domain surface so invalidation can never drift from the hooks that
 * created the entries. The `["auth", "me"]` pattern from use-auth is the
 * model every domain follows.
 */

export const authKeys = {
  me: ["auth", "me"] as const,
  /** First-run probe (MAR-032): true while no account exists yet. */
  registrationOpen: ["auth", "registration-open"] as const,
};

export const libraryKeys = {
  all: ["libraries"] as const,
  detail: (id: string) => ["libraries", id] as const,
  /** Items of one library, keyed by sort mode (becomes a server query at swap). */
  items: (id: string, sort: string) => ["libraries", id, "items", sort] as const,
  /** Media folders detected for first-run/import flows. */
  detectedFolders: ["libraries", "detected-folders"] as const,
  /** Live scan-pipeline state (walk → probe → enrich), fed by SSE events (MAR-101). */
  scanProgress: (id: string) => ["libraries", id, "scan", "progress"] as const,
  /** Aggregate scan progress across several libraries (wizard step 3, admin list). */
  scansProgress: ["libraries", "scan", "progress", "all"] as const,
};

export const itemKeys = {
  detail: (id: string) => ["items", id] as const,
  search: (query: string, filter: string) => ["search", query, filter] as const,
  favorites: ["favorites"] as const,
  continueWatching: ["playback", "continue-watching"] as const,
  /** Watched-progress fraction per item (grid progress bars). */
  progress: ["playback", "progress"] as const,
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
