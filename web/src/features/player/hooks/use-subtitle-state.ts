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

/** The profile subtitle preferences that steer the initial track. */
export interface SubtitleSelectionPreference {
  mode?: SubtitlePreferenceMode;
  preferredLanguage?: string;
  preferForced?: boolean;
  audioLanguage?: string | null;
}

/**
 * Subtitle state: the selected track, the sync offset and the appearance
 * preferences (persisted per browser), plus the default-track auto-select.
 * Split out of the provider (ADR-033) so the provider owns the playback
 * lifecycle, not the subtitle UI.
 */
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
  /* Subtitle appearance — a rendering preference, persisted per browser
     (localStorage), so it survives reloads and applies to every item. */
  const [subtitleStyle, setSubtitleStyleState] = useState<SubtitleStyle>(() => {
    try {
      const raw = window.localStorage.getItem(SUBTITLE_STYLE_KEY);
      if (raw) return sanitizeSubtitleStyle(JSON.parse(raw));
    } catch {
      // Corrupt or unavailable storage — defaults are fine.
    }
    return DEFAULT_SUBTITLE_STYLE;
  });
  /** True once the user has explicitly picked a subtitle (including Off) —
   *  suppresses the default-track auto-select so "Off" stays off. */
  const subtitleChosenRef = useRef(false);

  // A new item starts with no selection and the auto-select re-armed.
  useEffect(() => {
    subtitleChosenRef.current = false;
    setSubtitleState(null);
    setSubtitleOffsetState(0);
  }, [activeItemId]);

  /* Auto-select the initial track once tracks arrive, unless the user has
     already chosen (including choosing Off). The profile preferences decide
     which track (ADR-056 pure resolver). */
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
