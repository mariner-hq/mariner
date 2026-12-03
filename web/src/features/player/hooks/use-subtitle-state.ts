import { useCallback, useEffect, useRef, useState } from "react";

import { DEFAULT_SUBTITLE_STYLE, type SubtitleStyle } from "@/features/player/hooks/use-player";
import { SUBTITLE_STYLE_KEY } from "@/features/player/lib/player-constants";
import { sanitizeSubtitleStyle } from "@/features/player/lib/player-utils";
import {
  selectSubtitleTrack,
  type SubtitlePreferenceMode,
} from "@/features/player/lib/subtitle-preference";
import type { components } from "@/types/api";

type SubtitleResponse = components["schemas"]["SubtitleResponse"];

export interface SubtitleSelectionPreference {
  mode?: SubtitlePreferenceMode;
  preferredLanguage?: string;
  preferForced?: boolean;
  audioLanguage?: string | null;
}

/** Selected track, sync offset and appearance preferences (persisted per browser), plus the default-track auto-select. */
export function useSubtitleState(
  activeItemId: string,
  subtitleTracks: SubtitleResponse[] | undefined,
  preference: SubtitleSelectionPreference = {},
) {
  const {
    mode = "always",
    preferredLanguage = "",
    preferForced = false,
    audioLanguage = null,
  } = preference;
  const [subtitle, setSubtitleState] = useState<string | null>(null);
  const [subtitleOffset, setSubtitleOffsetState] = useState(0);
  const [subtitleStyle, setSubtitleStyleState] = useState<SubtitleStyle>(() => {
    try {
      const raw = window.localStorage.getItem(SUBTITLE_STYLE_KEY);
      if (raw) return sanitizeSubtitleStyle(JSON.parse(raw));
    } catch {
      // Corrupt or unavailable storage — defaults are fine.
    }
    return DEFAULT_SUBTITLE_STYLE;
  });
  /** True once the user explicitly picked a track (including Off); suppresses auto-select so "Off" stays off. */
  const subtitleChosenRef = useRef(false);

  useEffect(() => {
    subtitleChosenRef.current = false;
    setSubtitleState(null);
    setSubtitleOffsetState(0);
  }, [activeItemId]);

  useEffect(() => {
    if (subtitleChosenRef.current || subtitle !== null) return;
    const track = selectSubtitleTrack(
      subtitleTracks ?? [],
      mode,
      preferredLanguage,
      preferForced,
      audioLanguage,
    );
    if (track) setSubtitleState(track.id);
  }, [subtitleTracks, subtitle, mode, preferredLanguage, preferForced, audioLanguage]);

  const setSubtitle = useCallback((id: string | null) => {
    subtitleChosenRef.current = true;
    setSubtitleState(id);
  }, []);

  const setSubtitleOffset = useCallback((seconds: number) => {
    setSubtitleOffsetState(Math.max(-30, Math.min(30, seconds)));
  }, []);

  const setSubtitleStyle = useCallback((style: SubtitleStyle) => {
    setSubtitleStyleState(style);
    try {
      window.localStorage.setItem(SUBTITLE_STYLE_KEY, JSON.stringify(style));
    } catch {
      // Storage unavailable (privacy mode) — the change just doesn't persist.
    }
  }, []);

  return { subtitle, subtitleOffset, subtitleStyle, setSubtitle, setSubtitleOffset, setSubtitleStyle };
}
