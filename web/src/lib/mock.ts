/**
 * Typed dummy data for the scaffolding run (no API integration yet).
 * Shapes come from the generated OpenAPI types (ADR-031) so the later API
 * swap is mechanical. Artwork is seeded picsum placeholders; titles mirror
 * the shipped screen exports where they exist.
 */
import type { components } from "@/types/api";
import { ART_BASE_URL } from "@/lib/constants";

type ItemResponse = components["schemas"]["ItemResponse"];
type LibraryResponse = components["schemas"]["LibraryResponse"];
type UserResponse = components["schemas"]["UserResponse"];
type ActivityFeedEntryDto = components["schemas"]["ActivityFeedEntryDto"];

const poster = (seed: string) => `${ART_BASE_URL}/${seed}/342/513`;
// Real clock at module load so relative-time fixtures (devices, requests,
// activity) render sane values against `formatRelativeTime` (epoch-based).
const now = Math.floor(Date.now() / 1000);

function item(
  partial: Pick<ItemResponse, "id" | "title"> & Partial<ItemResponse>,
): ItemResponse {
  return {
    library_id: "lib-movies",
    path: `/media/${partial.id}.mkv`,
    size: 2_147_483_648,
    mtime: now,
    created_at: now,
    updated_at: now,
    has_overrides: false,
    genres: [],
    cast: [],
    crew: [],
    favorited: false,
    ...partial,
  };
}

export const mockLibraries: LibraryResponse[] = [
  { id: "lib-movies", name: "Movies", type: "movie", path: "/mnt/media/movies", last_scan_at: now - 7_200, scan_status: "idle", enrichment_status: "idle", enrichment_done: 0, enrichment_total: 0, enrichment_failed: 0, probe_status: "idle", probe_done: 0, probe_total: 0, probe_failed: 0, item_count: 248, trickplay_enabled: true, created_at: now, updated_at: now },
  { id: "lib-tv", name: "TV Shows", type: "tv", path: "/mnt/media/tv", last_scan_at: now - 86_400, scan_status: "idle", enrichment_status: "idle", enrichment_done: 0, enrichment_total: 0, enrichment_failed: 0, probe_status: "idle", probe_done: 0, probe_total: 0, probe_failed: 0, item_count: 86, trickplay_enabled: true, created_at: now, updated_at: now },
  { id: "lib-music", name: "Music", type: "music", path: "/mnt/media/music", last_scan_at: null, scan_status: "idle", enrichment_status: "idle", enrichment_done: 0, enrichment_total: 0, enrichment_failed: 0, probe_status: "idle", probe_done: 0, probe_total: 0, probe_failed: 0, item_count: 132, trickplay_enabled: true, created_at: now, updated_at: now },
];

export const mockItems: ItemResponse[] = [
  item({
    id: "item-example_title",
    title: "Example Title",
    library_id: "lib-movies",
    year: 2023,
    runtime: 118,
    content_rating: "PG-13",
    overview:
      "A lone cartographer is stranded on a desolate planet where sound does not travel. To find the way home she must map the silence itself.",
    poster_url: poster("example_title"),
    vote_average: 8.2,
    vote_count: 4_102,
    genres: [{ id: "g-sci-fi", name: "Science Fiction" }, { id: "g-drama", name: "Drama" }],
    cast: [
      { id: "c1", person_id: "p1", name: "Vera Lindqvist", character_name: "Dr. Annika Søre", billing_order: 0 },
      { id: "c2", person_id: "p2", name: "Theo Marchetti", character_name: "Command Elio Vann", billing_order: 1 },
      { id: "c3", person_id: "p3", name: "June Okafor", character_name: "Pilot Rhea", billing_order: 2 },
    ],
    crew: [
      { id: "cr1", person_id: "p4", name: "Ingrid Halvorsen", job: "Director" },
      { id: "cr2", person_id: "p5", name: "Sam Whitfield", job: "Writer" },
    ],
    favorited: true,
  }),
  item({
    id: "item-submerged",
    title: "Example Title",
    library_id: "lib-movies",
    year: 2024,
    runtime: 104,
    content_rating: "PG",
    overview:
      "A mathematician obsessed with perfect shapes discovers a glowing geometry beneath the harbor — and it is growing.",
    poster_url: poster("submerged"),
    genres: [{ id: "g-sci-fi", name: "Science Fiction" }, { id: "g-mystery", name: "Mystery" }],
    cast: [
      { id: "c4", person_id: "p6", name: "Ada Belmont", character_name: "Dr. Iris Fontaine", billing_order: 0 },
    ],
    crew: [{ id: "cr3", person_id: "p7", name: "Louis Reyes", job: "Director" }],
    favorited: false,
  }),
  item({
    id: "item-example_title",
    title: "Example Title",
    library_id: "lib-movies",
    year: 2022,
    runtime: 127,
    content_rating: "R",
    overview:
      "In a city that never dries, a retired fixer takes one last job: deliver a girl to the only district the rain can't reach.",
    poster_url: poster("example_title"),
    genres: [{ id: "g-noir", name: "Neo-noir" }, { id: "g-thriller", name: "Thriller" }],
    cast: [
      { id: "c5", person_id: "p8", name: "Marcus Webb", character_name: "Cal Draper", billing_order: 0 },
      { id: "c6", person_id: "p9", name: "Lena Ortiz", character_name: "Nova", billing_order: 1 },
    ],
    crew: [{ id: "cr4", person_id: "p10", name: "Hiro Tanaka", job: "Director" }],
    favorited: false,
  }),
  item({
    id: "item-example_title",
    title: "Example Title",
    library_id: "lib-movies",
    year: 2021,
    runtime: 96,
    content_rating: "PG",
    overview:
      "Two estranged siblings inherit their grandfather's compass shop and one last expedition: find the place every compass points to.",
    poster_url: poster("example_title"),
    genres: [{ id: "g-adventure", name: "Adventure" }, { id: "g-family", name: "Family" }],
    cast: [
      { id: "c7", person_id: "p11", name: "Felix Osei", character_name: "Jonas Hale", billing_order: 0 },
    ],
    crew: [{ id: "cr5", person_id: "p12", name: "Marta Keller", job: "Director" }],
    favorited: true,
  }),
  item({
    id: "item-echoes",
    title: "Example Title",
    library_id: "lib-movies",
    year: 2023,
    runtime: 111,
    content_rating: "TV-MA",
    overview:
      "A sound archivist begins hearing yesterday in today's recordings. The closer she listens, the further back the echoes reach.",
    poster_url: poster("echoes"),
    genres: [{ id: "g-horror", name: "Horror" }, { id: "g-mystery", name: "Mystery" }],
    cast: [{ id: "c8", person_id: "p13", name: "Priya Nair", character_name: "Elle Voss", billing_order: 0 }],
    crew: [{ id: "cr6", person_id: "p14", name: "Jonas Feld", job: "Director" }],
    favorited: false,
  }),
  item({
    id: "item-tidal",
    title: "Example Title",
    library_id: "lib-movies",
    year: 2024,
    runtime: 99,
    content_rating: "PG-13",
    overview:
      "A coastal rescue crew's calm season ends when a tide nobody predicted brings something ashore.",
    poster_url: poster("tidal"),
    genres: [{ id: "g-drama", name: "Drama" }, { id: "g-thriller", name: "Thriller" }],
    cast: [{ id: "c9", person_id: "p15", name: "Sofia Arden", character_name: "Chief Mara Kest", billing_order: 0 }],
    crew: [{ id: "cr7", person_id: "p16", name: "Elias North", job: "Director" }],
    favorited: false,
  }),
  item({
    id: "item-lighthouse",
    title: "Example Title",
    library_id: "lib-movies",
    year: 2020,
    runtime: 122,
    content_rating: "PG",
    overview:
      "After her father's disappearance, a keeper's daughter must keep the light — and the secret it guards — burning through one long winter.",
    poster_url: poster("lighthouse"),
    genres: [{ id: "g-drama", name: "Drama" }, { id: "g-mystery", name: "Mystery" }],
    cast: [{ id: "c10", person_id: "p17", name: "Céleste Moreau", character_name: "Marguerite", billing_order: 0 }],
    crew: [{ id: "cr8", person_id: "p18", name: "A. R. Vane", job: "Director" }],
    favorited: false,
  }),
  item({
    id: "item-deep-field",
    title: "Example Title",
    library_id: "lib-movies",
    year: 2025,
    runtime: 143,
    content_rating: "PG-13",
    overview:
      "The first crew to cross the Kuiper Belt sends home a picture that changes what the word “empty” means.",
    poster_url: poster("deep-field"),
    genres: [{ id: "g-sci-fi", name: "Science Fiction" }],
    cast: [{ id: "c11", person_id: "p19", name: "Owen Kall", character_name: "Cmdr. Silas Rook", billing_order: 0 }],
    crew: [{ id: "cr9", person_id: "p20", name: "Nadia Quinn", job: "Director" }],
    favorited: true,
  }),
  item({
    id: "item-example_title-s3e1",
    title: "Example Title — Season 3, Episode 1",
    library_id: "lib-tv",
    season_id: "s3",
    episode_number: 1,
    year: 2023,
    runtime: 52,
    content_rating: "TV-14",
    overview: "The crew of the freighter returns to a station that isn't where they left it.",
    poster_url: poster("example_title-s3e1"),
    genres: [{ id: "g-sci-fi", name: "Science Fiction" }],
    cast: [],
    crew: [],
    favorited: false,
  }),
  item({
    id: "item-example_title-s3e2",
    title: "Example Title — Season 3, Episode 2",
    library_id: "lib-tv",
    season_id: "s3",
    episode_number: 2,
    year: 2023,
    runtime: 48,
    content_rating: "TV-14",
    overview: "Two factions both claim the artifact. Neither is right.",
    poster_url: poster("example_title-s3e2"),
    genres: [{ id: "g-sci-fi", name: "Science Fiction" }],
    cast: [],
    crew: [],
    favorited: false,
  }),
  item({
    id: "item-example_title-s1e1",
    title: "Example Title — Episode 1",
    library_id: "lib-tv",
    season_id: "s1",
    episode_number: 1,
    year: 2024,
    runtime: 45,
    content_rating: "TV-MA",
    overview: "A detective returns to the harbor town she left twenty years ago, for a case with her own name on it.",
    poster_url: poster("example_title-s1e1"),
    genres: [{ id: "g-noir", name: "Neo-noir" }],
    cast: [],
    crew: [],
    favorited: false,
  }),
  item({
    id: "item-example_title-s1e2",
    title: "Example Title — Episode 2",
    library_id: "lib-tv",
    season_id: "s1",
    episode_number: 2,
    year: 2024,
    runtime: 47,
    content_rating: "TV-MA",
    overview: "The tide brings in the first body — and the first witness who won't talk.",
    poster_url: poster("example_title-s1e2"),
    genres: [{ id: "g-noir", name: "Neo-noir" }],
    cast: [],
    crew: [],
    favorited: false,
  }),
];

/** In-progress items for the continue-watching row (5%–95% of duration). */
export const mockContinueWatching: ItemResponse[] = [
  { ...mockItems[0], favorited: true },
  mockItems[2],
  mockItems[8],
];

/** Small helper: progress fraction per item id for watched bars. */
export const mockProgress: Record<string, number> = {
  "item-example_title": 0.45,
  "item-example_title": 0.12,
  "item-example_title-s3e1": 0.78,
};

export const mockUsers: UserResponse[] = [
  { id: "u-admin", username: "alice", display_name: "Alice", is_admin: true, created_at: now, updated_at: now },
  { id: "u-user", username: "bob", display_name: "Bob", is_admin: false, created_at: now, updated_at: now },
  { id: "u-kid", username: "charlie", display_name: "Charlie", is_admin: false, max_content_rating: "PG", created_at: now, updated_at: now },
];

export const mockActivityFeed: ActivityFeedEntryDto[] = [
  { id: "evt-1", event_name: "library.scanned", event_data: { library: "Movies", items: 248 }, created_at: now - 3_600 },
  { id: "evt-2", event_name: "stream.started", event_data: { item: "Example Title" }, created_at: now - 7_200 },
  { id: "evt-3", event_name: "item.enriched", event_data: { item: "Example Title" }, created_at: now - 86_400 },
];

export function getItem(id: string): ItemResponse | undefined {
  return mockItems.find((entry) => entry.id === id);
}

export function getLibrary(id: string): LibraryResponse | undefined {
  return mockLibraries.find((entry) => entry.id === id);
}

export function itemsForLibrary(libraryId: string): ItemResponse[] {
  return mockItems.filter((entry) => entry.library_id === libraryId);
}

/* ── Player (area 07) ─────────────────────────────────────────────────── */

export interface PlayerChapter {
  id: string;
  title: string;
  /** Start time in seconds. */
  time: number;
}

export interface PlayerQuality {
  id: string;
  label: string;
  bitrate: string;
  description?: string;
  /** True when this tier requires a transcode (capability decision, MAR-028). */
  transcoding?: boolean;
}

export interface PlayerAudioTrack {
  id: string;
  label: string;
  language: string;
  channels: string;
  isDefault?: boolean;
}

export interface PlayerSubtitleTrack {
  id: string;
  label: string;
  language: string;
}

export interface PlayerCastDevice {
  id: string;
  name: string;
  kind: "browser" | "tv" | "speaker" | "phone";
  status: "playing" | "ready";
}

/** The 07-video-player mock: one episode's playback context. */
export interface PlayerContext {
  itemId: string;
  title: string;
  episodeLabel: string;
  duration: number;
  backdropSeed: string;
  resumeAt: number;
  hasRecap: boolean;
  recapBullets: string[];
  introEndSeconds: number;
  chapters: PlayerChapter[];
  qualities: PlayerQuality[];
  audioTracks: PlayerAudioTrack[];
  subtitleTracks: PlayerSubtitleTrack[];
  devices: PlayerCastDevice[];
}

export const mockPlayer: PlayerContext = {
  itemId: "item-example_title-s3e4",
  title: "Example Title",
  episodeLabel: "S3:E4 Reload",
  duration: 2_590, // 43:10
  backdropSeed: "example_title-s3e4",
  resumeAt: 754, // 12:34
  hasRecap: true,
  recapBullets: [
    "Holden struggles with the protomolecule's lingering effects.",
    "The Rocinante navigates hostile territory near Ganymede.",
    "A critical piece of evidence changes hands in secret.",
  ],
  introEndSeconds: 45,
  chapters: [
    { id: "ch-1", title: "Cold Start", time: 0 },
    { id: "ch-2", title: "The Relay", time: 512 },
    { id: "ch-3", title: "Ganymede Approach", time: 1_034 },
    { id: "ch-4", title: "Handover", time: 1_620 },
    { id: "ch-5", title: "Burn", time: 2_210 },
  ],
  qualities: [
    { id: "q-auto", label: "Auto", bitrate: "720p · 3.2 Mbps", description: "Recommended based on connection", transcoding: true },
    { id: "q-4k", label: "Original", bitrate: "4K HDR · 24.5 Mbps" },
    { id: "q-1080", label: "1080p", bitrate: "8 Mbps", transcoding: true },
    { id: "q-720", label: "720p", bitrate: "4 Mbps", transcoding: true },
    { id: "q-480", label: "480p", bitrate: "1.5 Mbps", transcoding: true },
  ],
  audioTracks: [
    { id: "au-1", label: "English 5.1", language: "en", channels: "Surround Sound (Default)", isDefault: true },
    { id: "au-2", label: "English", language: "en", channels: "Audio Description" },
    { id: "au-3", label: "Spanish", language: "es", channels: "Stereo" },
    { id: "au-4", label: "French", language: "fr", channels: "Stereo" },
  ],
  subtitleTracks: [
    { id: "sub-1", label: "English", language: "en" },
    { id: "sub-2", label: "English (SDH)", language: "en" },
    { id: "sub-3", label: "Español", language: "es" },
    { id: "sub-4", label: "Français", language: "fr" },
  ],
  devices: [
    { id: "dev-browser", name: "This Browser", kind: "browser", status: "playing" },
    { id: "dev-tv", name: "Living Room TV", kind: "tv", status: "ready" },
    { id: "dev-bedroom", name: "Bedroom Chromecast", kind: "tv", status: "ready" },
    { id: "dev-kitchen", name: "Kitchen Speaker", kind: "speaker", status: "ready" },
  ],
};

/** Next-episode card in the player (area 07) — replaces JSX literals. */
export const mockNextUp = {
  title: "Example Title",
  episodeLabel: "S3:E5",
  episodeName: "Example Title",
  durationMinutes: 45,
  backdropSeed: "example_title-s3e4",
};

/* ── Party mode (area 17): session + gesture-remote context ────────────── */

export interface PartyAttendee {
  name: string;
  seed: string;
  ready: boolean;
}

export interface MockPartyContext {
  attendees: PartyAttendee[];
  /** Ready-check card: the title guests are about to watch. */
  readyTitle: string;
  posterMeta: string;
  sessionTitle: string;
  sessionEpisode: string;
  pausedBy: string;
  duration: number;
  position: number;
  backdropSeed: string;
}

/** Watch-together session: ready-check title + synced-session episode. */
export const mockParty: MockPartyContext = {
  attendees: [
    { name: "Admin", seed: "alice", ready: true },
    { name: "Alex", seed: "alex", ready: true },
    { name: "Sam", seed: "sam", ready: false },
  ],
  readyTitle: "Blade Runner 2049",
  sessionTitle: "Example Title",
  sessionEpisode: "S1:E3 • Cause of Death",
  pausedBy: "Mom",
  duration: 2_712,
  position: 863, // 14:23
  backdropSeed: "blade-runner-party",
  posterMeta: "2017 · 2h 44m",
};

/** Now-playing mini-card on the gesture remote (area 17). */
export const mockRemoteNowPlaying = {
  title: "Example Title",
  episodeLine: "S1:E3 • 45:12",
  seed: "silent-sea-now",
};

/** Quality + device options for the download dialog (area 14) — the browser
 *  device's label comes from strings.player.thisBrowser at the call site. */
export const mockDownloadOptions = {
  qualities: [
    { value: "720p", size: "1.2 GB" },
    { value: "480p", size: "640 MB" },
  ],
  devices: ["Alice's iPhone", "Kitchen Tablet"],
};

/** Request-inbox preview card on the guest request page (area 13). */
export const mockGuestRequestItem = {
  title: "The Lighthouse Keeper",
  meta: "Movie · 1998",
};

/* ── Collections & favorites (area 08) ────────────────────────────────── */

export interface MockCollection {
  id: string;
  name: string;
  type: "manual" | "smart";
  items: string[];
}

export const mockCollections: MockCollection[] = [
  {
    id: "col-scifi",
    name: "Sci-Fi Favorites",
    type: "manual",
    items: ["item-example_title", "item-submerged", "item-deep-field", "item-example_title-s3e1", "item-example_title-s3e2"],
  },
  {
    id: "col-noir",
    name: "Neo-noir Nights",
    type: "manual",
    items: ["item-example_title", "item-example_title-s1e1"],
  },
  {
    id: "col-latest",
    name: "Recently Added",
    type: "smart",
    items: ["item-deep-field", "item-tidal", "item-submerged", "item-example_title-s1e2"],
  },
];

export function getCollection(id: string): MockCollection | undefined {
  return mockCollections.find((entry) => entry.id === id);
}

export function collectionItems(collection: MockCollection): ItemResponse[] {
  return collection.items.map(getItem).filter((entry): entry is ItemResponse => entry !== undefined);
}

/* ── Activity feed (area 09) ──────────────────────────────────────────── */

export type ActivityKind = "playback" | "scan" | "download" | "favorite" | "enrich" | "share";

export interface ActivityEntry {
  id: string;
  kind: ActivityKind;
  title: string;
  detail?: string;
  /** Unix epoch seconds; 0 = just now. */
  time: number;
  unread?: boolean;
}

export const mockActivity: ActivityEntry[] = [
  { id: "act-1", kind: "playback", title: "Playback started: Example Title", detail: "Living Room TV", time: 0, unread: true },
  { id: "act-2", kind: "scan", title: "Library scan complete", detail: "Added 4 new movies", time: 0, unread: true },
  { id: "act-3", kind: "download", title: "Download finished: Example Title", detail: "720p · 1.2 GB", time: now - 3_600, unread: true },
  { id: "act-4", kind: "favorite", title: "Alice favorited Example Title", time: now - 7_200 },
  { id: "act-5", kind: "enrich", title: "Metadata refreshed: 12 items", detail: "TMDb", time: now - 86_400 },
  { id: "act-6", kind: "share", title: "Share link created: Movies", detail: "Expires in 7 days", time: now - 172_800 },
];

/* ── Presence (area 09) ──────────────────────────────────────────────── */

export interface PresenceEntry {
  /** Stable identity — the name is display data and not guaranteed unique. */
  id: string;
  name: string;
  seed: string;
  activity: string;
}

export const mockPresence: PresenceEntry[] = [
  { id: "p-alice", name: "Alice", seed: "alice", activity: "Watching Example Title" },
  { id: "p-bob", name: "Bob", seed: "bob", activity: "Browsing TV Shows" },
  { id: "p-charlie", name: "Charlie", seed: "charlie", activity: "In the Music library" },
];

/* ── Admin: users (area 10) ───────────────────────────────────────────── */

export interface UserWatchStats {
  hoursThisWeek: number;
  hoursToday: number;
  titlesWatched: number;
  dayStreak: number;
}

export interface UserSettings {
  maxContentRating: string | null;
  pin: string | null;
  libraryIds: string[];
  screenTimeEnabled: boolean;
  dailyLimitMinutes: number;
  windowStart: string;
  windowEnd: string;
  stats: UserWatchStats;
}

export const mockUserSettings: Record<string, UserSettings> = {
  "u-admin": {
    maxContentRating: null,
    pin: null,
    libraryIds: ["lib-movies", "lib-tv", "lib-music"],
    screenTimeEnabled: false,
    dailyLimitMinutes: 0,
    windowStart: "06:00",
    windowEnd: "22:00",
    stats: { hoursThisWeek: 6.5, hoursToday: 1.2, titlesWatched: 14, dayStreak: 5 },
  },
  "u-user": {
    maxContentRating: null,
    pin: null,
    libraryIds: ["lib-movies", "lib-tv"],
    screenTimeEnabled: true,
    dailyLimitMinutes: 120,
    windowStart: "07:00",
    windowEnd: "21:00",
    stats: { hoursThisWeek: 9.8, hoursToday: 2.1, titlesWatched: 22, dayStreak: 8 },
  },
  "u-kid": {
    maxContentRating: "PG",
    pin: "1234",
    libraryIds: ["lib-movies"],
    screenTimeEnabled: true,
    dailyLimitMinutes: 60,
    windowStart: "08:00",
    windowEnd: "19:00",
    stats: { hoursThisWeek: 4.2, hoursToday: 0.8, titlesWatched: 31, dayStreak: 12 },
  },
};

export function getUserSettings(id: string): UserSettings | undefined {
  return mockUserSettings[id];
}

/* ── Admin: libraries / scan / storage (area 11) ──────────────────────── */

export interface LibrarySchedule {
  libraryId: string;
  enabled: boolean;
  frequency: "daily" | "weekly" | "manual";
  time: string;
}

export const mockSchedules: LibrarySchedule[] = [
  { libraryId: "lib-movies", enabled: true, frequency: "daily", time: "02:00" },
  { libraryId: "lib-tv", enabled: true, frequency: "weekly", time: "03:00" },
  { libraryId: "lib-music", enabled: false, frequency: "manual", time: "04:00" },
];

export const mockStorageHealth = {
  totalBytes: 8_000_000_000_000,
  usedBytes: 5_240_000_000_000,
  perLibrary: [
    { libraryId: "lib-movies", bytes: 3_120_000_000_000 },
    { libraryId: "lib-tv", bytes: 1_860_000_000_000 },
    { libraryId: "lib-music", bytes: 260_000_000_000 },
  ],
  lastCheck: now,
};

export interface DuplicateGroup {
  id: string;
  title: string;
  itemIds: string[];
}

export const mockDuplicates: DuplicateGroup[] = [
  { id: "dup-1", title: "Example Title (2008)", itemIds: ["item-example_title", "item-example_title"] },
  { id: "dup-2", title: "Example Title (2023)", itemIds: ["item-echoes", "item-tidal"] },
];

export interface BackupState {
  lastBackupAt: number | null;
  scheduleEnabled: boolean;
}

export const mockBackup: BackupState = {
  lastBackupAt: now - 540_000,
  scheduleEnabled: true,
};

export const mockScanState = {
  percent: 33,
  located: 120,
  processed: 40,
  total: 120,
};

/* ── Admin: settings / devices / webhooks (area 12) ───────────────────── */

export interface MockWebhook {
  id: string;
  url: string;
  eventTypes: string[];
  enabled: boolean;
  createdAt: number;
}

export const mockWebhooks: MockWebhook[] = [
  { id: "wh-1", url: "https://hooks.example.com/mariner", eventTypes: ["library.scanned", "stream.started"], enabled: true, createdAt: now - 800_000 },
  { id: "wh-2", url: "https://notify.example.net/webhook", eventTypes: ["item.enriched"], enabled: false, createdAt: now - 1_400_000 },
];

export interface MockDevice {
  id: string;
  name: string;
  /** Client platform label (Chromecast, iOS, Android, Chrome). */
  kind: "Chromecast" | "iOS" | "Android" | "Chrome";
  lastSeen: number;
  current?: boolean;
}

export const mockDevices: MockDevice[] = [
  { id: "dev-1", name: "Living Room TV", kind: "Chromecast", lastSeen: 0, current: true },
  { id: "dev-2", name: "Alice's iPhone", kind: "iOS", lastSeen: now - 3_600 },
  { id: "dev-3", name: "Office Desktop", kind: "Chrome", lastSeen: now - 86_400 },
  { id: "dev-4", name: "Kitchen Tablet", kind: "Android", lastSeen: now - 604_800 },
];

export interface HealthIssue {
  id: string;
  severity: "error" | "warning";
  title: string;
  detail: string;
}

export const mockHealthReport: HealthIssue[] = [
  { id: "h-1", severity: "error", title: "Missing file: Example Title", detail: "Path not found on disk" },
  { id: "h-2", severity: "warning", title: "Corrupt probe: Example Title", detail: "Container could not be probed — possible truncation" },
];

/* ── Guest sharing & requests (area 13) ───────────────────────────────── */

export interface MockShareToken {
  id: string;
  target: string;
  scopeType: "library" | "item";
  status: "active" | "expired" | "revoked";
  expiresAt: number | null;
}

export const mockShareTokens: MockShareToken[] = [
  { id: "tok-1", target: "Movies", scopeType: "library", status: "active", expiresAt: null },
  { id: "tok-2", target: "Example Title", scopeType: "item", status: "active", expiresAt: now + 700_000 },
  { id: "tok-3", target: "TV Shows", scopeType: "library", status: "expired", expiresAt: now - 2_300_000 },
  { id: "tok-4", target: "Example Title", scopeType: "item", status: "revoked", expiresAt: null },
];

export interface MockRequest {
  id: string;
  title: string;
  url?: string;
  note?: string;
  status: "pending" | "fulfilled";
  createdAt: number;
}

export const mockRequests: MockRequest[] = [
  { id: "req-1", title: "Dune: Part Three", url: "https://www.imdb.com/title/tt1234567/", note: "Heard it's great in IMAX.", status: "pending", createdAt: now - 3_600 },
  { id: "req-2", title: "Example Title — Season 4", status: "fulfilled", createdAt: now - 172_800 },
  { id: "req-3", title: "Past Lives", url: "https://www.themoviedb.org/movie/666277", status: "pending", createdAt: now - 604_800 },
];

/* ── Downloads (area 14) ──────────────────────────────────────────────── */

export interface MockDownload {
  id: string;
  title: string;
  quality: string;
  sizeBytes: number;
  progress: number;
  status: "active" | "paused" | "done" | "failed";
  expiresAt: number | null;
}

export const mockDownloads: MockDownload[] = [
  { id: "dl-1", title: "Example Title", quality: "720p", sizeBytes: 1_230_000_000, progress: 64, status: "active", expiresAt: null },
  { id: "dl-2", title: "Example Title", quality: "720p", sizeBytes: 1_100_000_000, progress: 100, status: "done", expiresAt: now + 1_700_000 },
  { id: "dl-3", title: "Example Title", quality: "480p", sizeBytes: 640_000_000, progress: 30, status: "paused", expiresAt: null },
];

/* ── Onboarding / meta (area 15) ──────────────────────────────────────── */

export interface DetectedFolder {
  path: string;
  type: string;
  size_bytes: number;
  item_count: number;
}

export const mockDetectedFolders: DetectedFolder[] = [
  { path: "/mnt/media/movies", type: "movie", size_bytes: 2_400_000_000_000, item_count: 142 },
  { path: "/mnt/media/tv", type: "tv", size_bytes: 1_800_000_000_000, item_count: 86 },
];

export interface RoadmapRelease {
  version: string;
  title: string;
  items: string[];
}

export const mockRoadmapReleases: RoadmapRelease[] = [
  {
    version: "0.9",
    title: "What's new",
    items: ["Watch together — party mode", "Guest sharing with share links", "Per-library scan scheduling"],
  },
  {
    version: "0.8",
    title: "Foundations",
    items: ["Offline downloads", "Parental controls & PIN", "Metadata enrichment with TMDb"],
  },
];
