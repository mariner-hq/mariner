import type { components } from "@/types/api";

type SubtitleResponse = components["schemas"]["SubtitleResponse"];

export type SubtitlePreferenceMode = "off" | "always" | "foreign_audio";

/**
 * Pure resolver. `foreign_audio` picks a track only when the preferred language
 * is set and differs from the audio; `always` prefers that language (forced
 * first when requested), then the container default, then the first servable
 * track. Only servable formats (srt/ass/vtt) count, and a `null` language is a miss.
 */
export function selectSubtitleTrack(
  tracks: SubtitleResponse[],
  mode: SubtitlePreferenceMode,
  preferredLanguage: string,
  preferForced: boolean,
  audioLanguage: string | null,
): SubtitleResponse | null {
  if (mode === "off") return null;

  const servable = tracks.filter((track) => track.servable);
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
