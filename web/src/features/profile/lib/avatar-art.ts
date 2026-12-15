/**
 * Built-in avatar art manifest: keys are the file stems of the WebP assets under
 * `web/public/avatars/`, and this list is the canonical set for the picker. The
 * backend validates only the key shape, so an unknown-but-well-formed key falls
 * back to initials.
 */

export const PORTRAITS = ["38", "39"] as const;
export const CREW = [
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

export const AVATAR_KEYS = [...PORTRAITS, ...CREW] as const;

export type AvatarKey = (typeof AVATAR_KEYS)[number];

const AVATAR_KEY_SET: ReadonlySet<string> = new Set(AVATAR_KEYS);

export function isAvatarKey(key: string | null | undefined): key is AvatarKey {
  return typeof key === "string" && AVATAR_KEY_SET.has(key);
}

/** The WebP route for a key, or `null` when unknown (the caller renders initials). */
export function avatarUrl(key: string | null | undefined): string | null {
  return isAvatarKey(key) ? `/avatars/${key}.webp` : null;
}

export function avatarSrc(key: AvatarKey): string {
  return `/avatars/${key}.webp`;
}
