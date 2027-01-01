import type { components } from "@/types/api";
import { languageCode } from "@/lib/media-codes";

type SubtitleResponse = components["schemas"]["SubtitleResponse"];

export type SubtitlePreferenceMode = "off" | "always" | "foreign_audio";

/**
 * Pure resolver. `foreign_audio` picks a track only when the preferred language
 * is set and differs from the audio; `always` prefers that language (forced
 * first when requested), then the container default. Only servable tracks count.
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

  const preferred = languageCode(preferredLanguage);
  if (mode === "foreign_audio" && (!preferred || preferred === languageCode(audioLanguage))) return null;

  if (preferredLanguage !== "") {
    const matches = servable.filter((track) => languageCode(track.language) === preferred);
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
