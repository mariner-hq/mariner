import type { components } from "@/types/api";
import { isServableSubtitleFormat } from "@/features/player/lib/player-utils";

type SubtitleResponse = components["schemas"]["SubtitleResponse"];

export type SubtitlePreferenceMode = "off" | "always" | "foreign_audio";

/**
 * Pure subtitle-track resolver (ADR-056). Given the profile's subtitle
 * preferences and the item's audio language, pick the initial track:
 *
 * - `off` → no track.
 * - `foreign_audio` → only when a preferred language is set and differs from
 *   the audio language; otherwise fall back to the container default.
 * - `always` → the preferred language match (forced preferred when set),
 *   else the container default, else the first servable track.
 *
 * Only servable formats (srt/ass/vtt) are considered. A `null` language is
 * treated as a miss, so an unrecognised preference falls back to `is_default`.
 */
export function selectSubtitleTrack(
  tracks: SubtitleResponse[],
  mode: SubtitlePreferenceMode,
  preferredLanguage: string,
  preferForced: boolean,
  audioLanguage: string | null,
): SubtitleResponse | null {
  if (mode === "off") return null;

  const servable = tracks.filter((track) => isServableSubtitleFormat(track.format));
  if (servable.length === 0) return null;

  const needsSubtitles =
    mode !== "foreign_audio" || (preferredLanguage !== "" && preferredLanguage !== audioLanguage);
  if (!needsSubtitles) {
    return servable.find((track) => track.is_default) ?? null;
  }

  if (preferredLanguage !== "") {
    const matches = servable.filter((track) => track.language === preferredLanguage);
    if (matches.length > 0) {
      if (preferForced) {
        return matches.find((track) => track.forced) ?? matches[0];
      }
      return matches[0];
    }
  }

  if (preferForced) {
    const forced = servable.find((track) => track.forced);
    if (forced) return forced;
  }

  return servable.find((track) => track.is_default) ?? null;
}
