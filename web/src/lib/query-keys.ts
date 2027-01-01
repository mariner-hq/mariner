/** Centralized TanStack Query keys: one helper set per domain surface, so invalidation can
 *  never drift from the hooks that created the entries. */

import type { FilterParams } from "@/lib/browse-model";

/** Preserve the domain prefix for mutation invalidation across history entries. */
export function listingKey(key: readonly unknown[], visit?: string) {
  return visit ? [...key, { visit }] : key;
}

export const setupKeys = { status: ["installation", "setup"] as const };

export const authKeys = {
  me: ["auth", "me"] as const,
  /** Registration status: true while no account exists yet. */
  registrationOpen: ["auth", "registration-open"] as const,
};

export const libraryKeys = {
  all: ["libraries"] as const,
  detail: (id: string) => ["libraries", id] as const,
  /** Detected media folders, keyed by the optional probe path so the library form's
   *  suggestions follow the typed folder; the setup wizard uses the unkeyed default. */
  detectedFolders: (path?: string) => ["libraries", "detected-folders", path ?? ""] as const,
};

function filtersWatched(rule: unknown): boolean {
  if (!rule || typeof rule !== "object") return false;
  if ("field" in rule) return rule.field === "watched";
  return "children" in rule && Array.isArray(rule.children) && rule.children.some(filtersWatched);
}

/** Compound browse queries — one key per scope + sort + filter combination, so changing either
 *  is a fresh cache entry (never a stale page). `scope`/`favoritesScope` are the prefixes
 *  mutations invalidate: a write that changes what a grid contains must invalidate the scope. */
export const browseKeys = {
  all: ["browse"] as const,
  related: (id: string, profileId: string, ceiling?: string | null) =>
    ["browse", "related", id, profileId, ceiling ?? null] as const,
  scope: (kind: string, id: string) => ["browse", kind, id] as const,
  favoritesScope: () => ["browse", "favorites"] as const,
  filtersWatched: (key: readonly unknown[]) => {
    if (key[0] !== "browse") return false;
    const filters = key[key[1] === "favorites" ? 3 : 4];
    return typeof filters === "object" && filters !== null && "watched_eq" in filters;
  },
  entries: (kind: string, id: string, sort: string, filters: FilterParams) =>
    [...browseKeys.scope(kind, id), sort, filters] as const,
  favorites: (sort: string, filters: FilterParams) =>
    [...browseKeys.favoritesScope(), sort, filters] as const,
};

export const itemKeys = {
  viewerPlayback: (viewer: string) => ["playback", viewer] as const,
  playback: (id: string, viewer: string) => [...itemKeys.viewerPlayback(viewer), id] as const,
  watchedChange: (id: string, viewer: string) => ["watched-change", viewer, id] as const,
  all: ["items"] as const,
  detail: (id: string) => ["items", id] as const,
  search: (query: string) => ["search", query] as const,
  searchAll: ["search"] as const,
  technicalInfo: (id: string) => ["items", id, "technical-info"] as const,
  isTechnicalInfo: (key: readonly unknown[]) => key[0] === "items" && key[2] === "technical-info",
  images: (id: string) => ["items", id, "images"] as const,
  metadata: (id: string) => ["items", id, "metadata"] as const,
};

export const subtitleKeys = {
  list: (id: string) => ["items", id, "subtitles"] as const,
};

export const showKeys = {
  all: ["shows"] as const,
  detail: (id: string) => ["shows", id] as const,
  seasonDetail: (id: string) => ["seasons", id] as const,
  seasonsAll: ["seasons"] as const,
  seasonItems: (seasonId: string) => ["seasons", seasonId, "items"] as const,
  related: (id: string, profileId: string, ceiling?: string | null) =>
    ["browse", "related", "show", id, profileId, ceiling ?? null] as const,
};

export const personKeys = {
  all: ["people"] as const,
  detail: (id: string) => ["people", id] as const,
  list: (sort: string, roles: readonly string[]) => ["people", "list", sort, roles] as const,
  search: (query: string) => ["people", "search", query] as const,
};

export const genreKeys = {
  page: (id: string, limit: number, offset: number) => [...genreKeys.items(id, limit), offset] as const,
  all: ["genres"] as const,
  detail: (id: string) => ["genres", id] as const,
  items: (id: string, limit: number) => ["genres", id, "items", limit] as const,
  list: ["genres", "list"] as const,
};

/** Home-screen row queries — kept off `itemKeys.detail` so fixture rows never collide with a real item id. */
export const musicKeys = {
  all: ["music"] as const,
  artists: ["music", "artists"] as const,
  artist: (id: string) => ["music", "artist", id] as const,
  album: (id: string) => ["music", "album", id] as const,
  tracks: (id: string) => ["music", "album", id, "tracks"] as const,
};

export const homeKeys = {
  /** One request carrying every home section. */
  feed: ["home", "feed"] as const,
};

export const artworkRevisionKey = ["artwork-revision"] as const;

export const collectionKeys = {
  contains: (kind: "item" | "show", id: string) => [...collectionKeys.all, "contains", kind, id] as const,
  all: ["collections"] as const,
  detail: (id: string) => ["collections", id] as const,
  items: (id: string) => ["collections", id, "items"] as const,
};

export const smartPlaylistKeys = {
  // Saved lists can be cached without the rule tree that produced them.
  mayFilterWatched: (key: readonly unknown[]) =>
    (key[0] === "smart-playlists" && key[3] === "items") ||
    (key[0] === "smart-playlist-preview" && filtersWatched(key[1])),
  /** Invalidation root — also the prefix every detail/items key shares. */
  all: ["smart-playlists"] as const,
  /** The owner's playlist list — its own key, so the preview is not invalidated with it. */
  list: ["smart-playlists", "list"] as const,
  detail: (id: string) => ["smart-playlists", "detail", id] as const,
  items: (id: string) => ["smart-playlists", "detail", id, "items"] as const,
  /** The builder's live match count, keyed by the draft filter + sorts as values (no stringified blob). */
  preview: (filter: unknown, sorts: readonly string[]) =>
    ["smart-playlist-preview", filter, sorts] as const,
};

export const activityKeys = {
  feeds: ["activity", "feed"] as const,
  feed: (page: number) => [...activityKeys.feeds, page] as const,
  recentRoot: ["activity", "recent"] as const,
  /** The admin overview's real recent-activity list — its own root so it can never collide
   *  with the mock `feed` rows. Keyed by limit: different page sizes must not share a payload. */
  recent: (limit: number) => [...activityKeys.recentRoot, limit] as const,
};

export const downloadKeys = {
  page: (offset: number) => ["downloads", "page", offset] as const,
  all: ["downloads"] as const,
  tiers: (itemId: string) => ["downloads", "tiers", itemId] as const,
};

export const partyKeys = {
  remote: ["party", "remote"] as const,
  lists: ["party", "list"] as const,
  detail: (id: string) => ["party", "detail", id] as const,
  /** The room's chat ring — written by SSE appends + reconnect backfill, never fetched.
   *  Kept OUT of the detail key so message volume never churns the seat/transport row. */
  chat: (id: string) => ["party", "chat", id] as const,
};

export const playerKeys = {
  recoveryAccess: (itemId: string) => ["player", itemId, "recovery-access"] as const,
  /** Stale immediately: sessions expire server-side, so reopening the player must always mint
   *  a fresh one, and a far seek re-mints at the new position (new key). */
  hls: (
    itemId: string,
    startSeconds: number | null,
    subtitleTrackId: string | null = null,
    hdr = false,
    audioIndex?: number,
  ) =>
    [
      "player",
      itemId,
      "hls",
      startSeconds ?? "pending",
      subtitleTrackId ?? "none",
      hdr ? "hdr" : "sdr",
      ...(audioIndex === undefined ? [] : [audioIndex]),
    ] as const,
  subtitles: (itemId: string) => ["player", itemId, "subtitles"] as const,
  trickplay: (itemId: string) => ["player", itemId, "trickplay"] as const,
  markers: (itemId: string) => ["player", itemId, "markers"] as const,
  nextUp: (itemId: string) => ["player", itemId, "next-up"] as const,
  previous: (itemId: string) => ["player", itemId, "previous-episode"] as const,
  seasons: (showId: string) => ["shows", showId, "player-seasons"] as const,
  episodes: (seasonId: string) => ["seasons", seasonId, "player-episodes"] as const,
  episodeProgress: (ids: string[], viewer: string) => ["player", "episode-progress", viewer, ids] as const,
  includesEpisodeProgress: (key: readonly unknown[], id: string, viewer: string) =>
    key[0] === "player" && key[1] === "episode-progress" && key[2] === viewer && Array.isArray(key[3]) && key[3].includes(id),
  isEpisodeNeighbour: (key: readonly unknown[]) =>
    key[0] === "player" && (key[2] === "next-up" || key[2] === "previous-episode"),
  playbackLaunch: (itemId: string, viewerId: string, launch: number) => ["player", itemId, "launch", viewerId, launch] as const,
};

export const adminUserKeys = {
  all: ["admin", "users"] as const,
  detail: (id: string) => ["admin", "users", id] as const,
  settings: (id: string) => ["admin", "users", id, "settings"] as const,
};

export const systemKeys = {
  info: ["system", "info"] as const,
  storage: ["system", "storage"] as const,
};

export const sessionKeys = {
  page: (offset: number) => ["sessions", offset] as const,
  all: ["sessions"] as const,
};

export const deviceKeys = {
  own: ["me", "devices"] as const,
  all: ["devices"] as const,
};

export const scheduledTaskKeys = {
  all: ["admin", "scheduled-tasks"] as const,
  runs: (id: string) => ["admin", "scheduled-tasks", id, "runs"] as const,
  kinds: ["admin", "job-kinds"] as const,
};

export const settingKeys = {
  all: ["settings"] as const,
};

export const backupKeys = {
  all: ["backups"] as const,
};

export const duplicateKeys = {
  all: ["duplicates"] as const,
  resolved: ["duplicates", "resolved"] as const,
};

export const healthKeys = {
  all: ["health"] as const,
  providers: ["health", "providers"] as const,
  needsReview: (type: "movie" | "tv", page: number) => ["health", "needs-review", type, page] as const,
  pending: (
    filter: { type?: string; libraryId?: string; bucket?: string },
    page: number,
    limit: number,
  ) => ["health", "pending", filter, page, limit] as const,
};

export const jobKeys = {
  all: ["admin", "jobs"] as const,
  summary: () => [...jobKeys.all, "summary"] as const,
  list: (filter: { status?: string; kind?: string; limit?: number; offset?: number }) =>
    [...jobKeys.all, "list", filter] as const,
  runs: (id: string) => [...jobKeys.all, id, "runs"] as const,
};

export const adminDownloadKeys = {
  page: (offset: number) => ["admin", "downloads", offset] as const,
  all: ["admin", "downloads"] as const,
};

export const userStatsKeys = {
  detail: (id: string) => ["users", id, "stats"] as const,
};

/** The profile record itself rides `authKeys.me`; these keys cover preferences, devices, and stats. */
export const profileKeys = {
  tourDismissal: (profileId: string) => ["profile", "tour-dismissal", profileId] as const,
  all: ["profile"] as const,
  preferences: ["profile", "preferences"] as const,
  preferenceEdit: (key: string) => `profile:preference:${key}`,
  sessions: ["profile", "sessions"] as const,
  stats: ["profile", "stats"] as const,
};

export const trickplayKeys = {
  status: (libraryId: string) => ["trickplay-status", libraryId] as const,
};

export const webhookKeys = {
  all: ["webhooks"] as const,
};

export const themeKeys = {
  all: ["themes"] as const,
  engine: ["themes", "engine"] as const,
};

export const shareTokenKeys = {
  all: ["share-tokens"] as const,
  /** Title-sorted items of one library for the create-share item picker. Its own root: the picker
   *  stores a bare `ItemSummary[]`, which must never collide with the grid's paginated `libraryKeys.items`. */
  items: (libraryId: string) => ["share-tokens", "items", libraryId] as const,
};

export const metaKeys = {
  changelog: ["changelog"] as const,
};

export const guestKeys = {
  scope: (token: string) => ["guest", "scope", token] as const,
  /** `libraryId` selects the library for server-scoped tokens (empty for library tokens); `q` is the title search. */
  libraryItems: (token: string, libraryId: string, q: string) =>
    ["guest", "items", token, libraryId, q] as const,
  item: (token: string, id: string) => ["guest", "item", token, id] as const,
  show: (token: string, id: string) => ["guest", "show", token, id] as const,
  seasonItems: (token: string, id: string) => ["guest", "season-items", token, id] as const,
  subtitles: (token: string, id: string) => ["guest", "subtitles", token, id] as const,
  technicalInfo: (token: string, id: string) =>
    ["guest", "technical-info", token, id] as const,
  hls: (
    token: string,
    id: string,
    startSeconds: number,
    subtitleTrackId: string | null = null,
  ) => ["guest", "hls", token, id, startSeconds, subtitleTrackId ?? "none"] as const,
};

