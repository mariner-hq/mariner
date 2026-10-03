import { useCallback, useMemo } from "react";
import { usePreferences, useSetPreference } from "@/features/profile/hooks/use-preferences";
import type { Preference } from "@/features/profile/lib/preference-model";
import type { SubtitlePreferenceMode } from "@/features/player/lib/subtitle-preference";

function valueOf(preferences: Preference[] | undefined, key: string): unknown {
  return preferences?.find((preference) => preference.key === key)?.value;
}

function asBoolean(value: unknown, fallback: boolean): boolean {
  return typeof value === "boolean" ? value : fallback;
}

function asNumber(value: unknown, fallback: number): number {
  return typeof value === "number" ? value : fallback;
}

function asString(value: unknown, fallback: string): string {
  return typeof value === "string" ? value : fallback;
}

export interface PlayerPreferences {
  defaultVolume: number;
  autoplayNext: boolean;
  resumeBehaviour: "ask" | "resume" | "restart";
  subtitleMode: SubtitlePreferenceMode;
  preferredLanguage: string;
  preferForced: boolean;
  setAutoplayNext: (value: boolean) => void;
  setDefaultVolume: (value: number) => void;
}

/**
 * The player's read/write view of the profile preference registry. Reads ride
 * the shared preferences query; writes are optimistic through the same hook.
 * Defaults mirror the registry so the player is correct before the query
 * resolves.
 */
export function usePlayerPreferences(): PlayerPreferences {
  const { data } = usePreferences();
  const { mutate } = useSetPreference();

  // Stable writers so the player context value never churns on render.
  const setAutoplayNext = useCallback(
    (value: boolean) => mutate({ key: "playback.autoplay_next", value }),
    [mutate],
  );
  const setDefaultVolume = useCallback(
    (value: number) => mutate({ key: "playback.default_volume", value }),
    [mutate],
  );

  return useMemo(() => {
    const resume = asString(valueOf(data, "playback.resume_behaviour"), "ask");
    const mode = asString(valueOf(data, "subtitles.default_mode"), "always");
    const volume = asNumber(valueOf(data, "playback.default_volume"), 70);

    return {
      defaultVolume: Math.max(0, Math.min(100, volume)),
      autoplayNext: asBoolean(valueOf(data, "playback.autoplay_next"), true),
      resumeBehaviour: resume === "resume" || resume === "restart" ? resume : "ask",
      subtitleMode: mode === "off" || mode === "foreign_audio" ? mode : "always",
      preferredLanguage: asString(valueOf(data, "subtitles.preferred_language"), ""),
      preferForced: asBoolean(valueOf(data, "subtitles.prefer_forced"), false),
      setAutoplayNext,
      setDefaultVolume,
    };
  }, [data, setAutoplayNext, setDefaultVolume]);
}
