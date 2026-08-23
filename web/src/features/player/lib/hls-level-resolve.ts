import type { Level } from "hls.js";

/**
 * Resolve the hls.js level index for a manual quality choice.
 *
 * Quality option ids are ladder indices into the session's `active_tiers`
 * (id 0 = the top tier, e.g. "1080p") — see `qualityOptionsFromTiers`. But
 * an hls.js level *index* is NOT the same coordinate system: hls.js reorders
 * the parsed levels by its own ABR heuristics, so the level at index `id`
 * is not necessarily the tier the user picked. To be safe, map the chosen
 * tier to its resolution height ("720p" -> 720) and find the parsed level
 * whose `height` matches, returning that level's index.
 *
 * Returns `null` when the choice can't yet be mapped (no parsed levels, an
 * unknown tier label, or a tier with no matching rendition) — callers fall
 * back to a no-op rather than guessing a wrong index.
 */
export function resolveHlsLevelIndex(
  levels: Level[] | undefined,
  tiers: string[] | undefined,
  qualityId: string,
): number | null {
  const ladderIndex = Number(qualityId);
  if (!Number.isInteger(ladderIndex) || ladderIndex < 0) return null;
  const label = tiers?.[ladderIndex];
  if (!label) return null;
  // A tier label is its resolution plus "p" ("1080p" -> 1080).
  const height = Number(label.replace("p", ""));
  if (!Number.isFinite(height)) return null;
  const idx = levels?.findIndex((level) => level.height === height);
  return idx !== undefined && idx >= 0 ? idx : null;
}
