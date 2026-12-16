import type { Level } from "hls.js";

import { AUTO_QUALITY_ID, type QualityOption } from "@/features/player/hooks/use-player";
import { activeLocale, strings } from "@/lib/strings";

const bitrateFormat = new Intl.NumberFormat(activeLocale, {
  minimumFractionDigits: 1, maximumFractionDigits: 1,
});

function mbps(value: number): string {
  return strings.units.mbps(bitrateFormat.format(value));
}

function autoQualityOption(): QualityOption {
  return {
    id: AUTO_QUALITY_ID,
    label: strings.player.auto,
    description: strings.player.recommended,
    bitrate: "",
  };
}

/** One option per HLS rendition, prefixed by Auto; labels use the rendition height.
 *  A rendition with no parsed height is dropped: hls.js would label it from the
 *  variant URL's directory name ("source" for the sub-480p tier), which is not a
 *  quality choice, so single-tier sessions present Auto only. */
export function qualityOptions(levels: Level[]): QualityOption[] {
  const options: QualityOption[] = [autoQualityOption()];
  levels.forEach((level, i) => {
    // The id IS the hls.js level index (used to switch `currentLevel`), so it
    // must stay the original array index even when a rendition is skipped.
    if (level.height <= 0) return;
    const bitrate = level.bitrate > 0 ? mbps(level.bitrate / 1_000_000) : "";
    options.push({ id: String(i), label: `${level.height}p`, bitrate });
  });
  return options;
}

/** Bitrate labels for the fixed 1080p/720p/480p ladder. Only used before hls.js
 *  parses the master playlist — LEVELS_UPDATED replaces it with measured values. */
const TIER_BITRATES: Record<string, string> = {
  "1080p": mbps(5),
  "720p": mbps(2.8),
  "480p": mbps(1.4),
};

/** Quality options straight from the session's active tiers, so the tab has a real
 *  list before the manifest parses. Ids are the ladder indices, matching the order
 *  hls.js reports; the placeholder `source` tier (sub-480p) is dropped. */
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
