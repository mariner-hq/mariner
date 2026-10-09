import { useCallback, useMemo } from "react";
import { usePreferences, useSetPreference } from "@/features/profile/hooks/use-preferences";
import type { SubtitlePreferenceMode } from "@/features/player/lib/subtitle-preference";

function asBoolean(value: unknown, fallback: boolean): boolean {
  return typeof value === "boolean" ? value : fallback;
}

function asNumber(value: unknown, fallback: number): number {
  return typeof value === "number" ? value : fallback;
}

function asString(value: unknown, fallback: string): string {
  return typeof value === "string" ? value : fallback;
}

export type OnFinishBehaviour = "stay" | "home" | "details";

export interface PlayerPreferences {
  defaultVolume: number;
  autoplayNext: boolean;
  /** Seconds to wait before the next episode auto-plays; 0 = immediately. */
  nextUpWait: number;
  resumeBehaviour: "ask" | "resume" | "restart";
  /** What to do when a movie or the last episode ends: stay on the last
   *  frame, go home, or open the item's detail page. */
  onFinish: OnFinishBehaviour;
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
    const byKey = new Map((data ?? []).map((preference) => [preference.key, preference.value]));
    const value = (key: string) => byKey.get(key);
    const resume = asString(value("playback.resume_behaviour"), "ask");
    const finish = asString(value("playback.on_finish"), "stay");
    const mode = asString(value("subtitles.default_mode"), "always");
    const volume = asNumber(value("playback.default_volume"), 70);
    const wait = asNumber(value("playback.next_up_wait"), 10);

    return {
      defaultVolume: Math.max(0, Math.min(100, volume)),
      autoplayNext: asBoolean(value("playback.autoplay_next"), true),
      nextUpWait: Math.max(0, Math.min(30, wait)),
      resumeBehaviour: resume === "resume" || resume === "restart" ? resume : "ask",
      onFinish: finish === "home" || finish === "details" ? finish : "stay",
      subtitleMode: mode === "off" || mode === "foreign_audio" ? mode : "always",
      preferredLanguage: asString(value("subtitles.preferred_language"), ""),
      preferForced: asBoolean(value("subtitles.prefer_forced"), false),
      setAutoplayNext,
      setDefaultVolume,
    };
  }, [data, setAutoplayNext, setDefaultVolume]);
}
