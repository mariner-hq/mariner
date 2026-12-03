import type { Level } from "hls.js";

/**
 * Map a manual quality id (a ladder index into the session's `active_tiers`) to an hls.js level
 * index: hls.js reorders levels by its own ABR heuristics, so match the tier's height instead.
 * Returns null when unmappable so callers no-op rather than guess a wrong index.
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
  const height = Number(label.replace("p", ""));
  if (!Number.isFinite(height)) return null;
  const idx = levels?.findIndex((level) => level.height === height);
  return idx !== undefined && idx >= 0 ? idx : null;
}
