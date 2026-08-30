import type { Level } from "hls.js";

import { AUTO_QUALITY_ID, type QualityOption } from "@/features/player/hooks/use-player";
import { strings } from "@/lib/strings";

/** The always-first Auto entry shared by both quality-list builders. */
function autoQualityOption(): QualityOption {
  return {
    id: AUTO_QUALITY_ID,
    label: strings.player.auto,
    description: strings.player.recommended,
    bitrate: "",
  };
}

/** One option per HLS rendition, prefixed by Auto. Labels come from the
 *  rendition's height when the playlist carries one. A rendition without a
 *  parsed height is dropped: hls.js falls back to the variant URL's directory
 *  name ("source" for the collapsed sub-480p tier — not a quality choice),
 *  so single-tier sessions present Auto only. */
export function qualityOptions(levels: Level[]): QualityOption[] {
  const options: QualityOption[] = [autoQualityOption()];
  levels.forEach((level, i) => {
    // The id IS the hls.js level index (used to switch `currentLevel`), so it
    // must stay the original array index even when a rendition is skipped.
    if (level.height <= 0) return;
    const bitrate = level.bitrate > 0 ? `${(level.bitrate / 1_000_000).toFixed(1)} Mbps` : "";
    options.push({ id: String(i), label: `${level.height}p`, bitrate });
  });
  return options;
}

/** Bitrate labels for the fixed rendition ladder (MAR-031: 1080p/720p/480p
 *  at 5000/2800/1400 kbps). Only used before hls.js parses the master
 *  playlist — LEVELS_UPDATED replaces the list with the real measured
 *  values. */
const TIER_BITRATES: Record<string, string> = {
  "1080p": "5.0 Mbps",
  "720p": "2.8 Mbps",
  "480p": "1.4 Mbps",
};

/** Quality options straight from the session response's active tiers, so the
 *  quality tab has a real list before the manifest finishes parsing. Ids are
 *  the ladder indices — the same ids hls.js reports, since the master
 *  playlist variant order matches the ladder order. The placeholder `source`
 *  tier (sub-480p sources) is dropped — Auto is the only choice there. */
export function qualityOptionsFromTiers(tiers: string[]): QualityOption[] {
  const options: QualityOption[] = [autoQualityOption()];
  tiers.forEach((tier, i) => {
    if (tier === "source") return;
    options.push({
      id: String(i),
      label: tier,
      bitrate: TIER_BITRATES[tier] ?? "",
    });
  });
  return options;
}
