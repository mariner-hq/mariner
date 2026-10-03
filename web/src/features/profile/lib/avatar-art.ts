/**
 * Built-in avatar art manifest.
 *
 * The keys are the file stems of the optimized WebP assets under
 * `web/public/avatars/`. The list is the single source of truth for the
 * avatar picker; a drift test (`__tests__/avatar-art.test.ts`) reads the
 * directory and fails if this manifest and the shipped art diverge. The
 * backend validates only the key *shape*, so the web owns the canonical set
 * (an unknown-but-well-formed key falls back to initials).
 */

export const AVATAR_KEYS = [
  "1", "1-1", "1-2",
  "2", "2-1", "2-2",
  "3", "3-1", "3-2",
  "4", "4-1", "4-2",
  "5", "5-1", "5-2",
  "6", "6-1", "6-2",
  "7", "7-1", "7-2",
  "8", "8-1", "8-2",
  "9", "9-1", "9-2",
  "10", "10-1", "10-2",
  "11", "11-1",
  "12", "12-1", "12-2",
  "13", "13-1", "13-2",
  "14", "14-1", "14-2",
  "15", "15-1", "15-2",
  "16", "16-1",
  "17", "17-1",
  "18", "18-1",
  "19", "19-1",
  "20", "20-1",
  "21", "21-1",
  "22", "22-1",
  "23", "23-1",
  "24", "24-1",
  "25", "25-1",
  "26", "26-1",
  "27", "27-1",
  "28", "28-1",
  "29", "29-1",
  "30", "30-1",
  "31",
  "32",
  "33",
  "34",
  "35",
  "36",
  "37",
] as const;

export type AvatarKey = (typeof AVATAR_KEYS)[number];

const AVATAR_KEY_SET: ReadonlySet<string> = new Set(AVATAR_KEYS);

/** True when `key` is one of the shipped built-in avatar keys. */
export function isAvatarKey(key: string | null | undefined): key is AvatarKey {
  return typeof key === "string" && AVATAR_KEY_SET.has(key);
}

/** The route for an avatar key's WebP asset, or `null` when the key is
 *  unknown (the caller renders the initials fallback). */
export function avatarUrl(key: string | null | undefined): string | null {
  return isAvatarKey(key) ? `/avatars/${key}.webp` : null;
}

/** The route for a known manifest key (never null). */
export function avatarSrc(key: AvatarKey): string {
  return `/avatars/${key}.webp`;
}
