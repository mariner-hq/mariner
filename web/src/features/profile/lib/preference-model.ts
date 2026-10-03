/**
 * Preference presentation model (MAR-155): maps a registry preference's
 * `kind` to a control, and a key to its label/hint/options. The server is the
 * source of truth for what a preference accepts — this module only decides how
 * to draw it. An unknown key still renders (falling back to the raw key) so a
 * new backend preference can never disappear from the page.
 */

import type { components } from "@/types/api";

export type PreferenceValueResponse = components["schemas"]["PreferenceValueResponse"];
export type Preference = PreferenceValueResponse;

/** The UI control a preference kind renders as. */
export type PreferenceControl = "switch" | "slider" | "select" | "language";

export function controlForKind(kind: string): PreferenceControl {
  switch (kind) {
    case "bool":
      return "switch";
    case "percent":
      return "slider";
    case "language":
      return "language";
    default:
      return "select";
  }
}

export interface PreferenceOption {
  value: string;
  label: string;
}

const RESUME_BEHAVIOUR: PreferenceOption[] = [
  { value: "ask", label: "Ask every time" },
  { value: "resume", label: "Resume automatically" },
  { value: "restart", label: "Restart from the beginning" },
];

const SUBTITLE_MODE: PreferenceOption[] = [
  { value: "off", label: "Off" },
  { value: "always", label: "Always on" },
  { value: "foreign_audio", label: "For foreign audio only" },
];

/** Allowed tokens for `oneof` preferences. The registry is the authority;
 *  this mirrors the two shipped keys. */
const ONE_OF_OPTIONS: Record<string, PreferenceOption[]> = {
  "playback.resume_behaviour": RESUME_BEHAVIOUR,
  "subtitles.default_mode": SUBTITLE_MODE,
};

export function oneOfOptions(key: string): PreferenceOption[] {
  return ONE_OF_OPTIONS[key] ?? [];
}

/** Common ISO 639-1 codes for the preferred-subtitle-language select. */
export const LANGUAGE_OPTIONS: PreferenceOption[] = [
  { value: "", label: "No preference" },
  { value: "en", label: "English" },
  { value: "es", label: "Spanish" },
  { value: "fr", label: "French" },
  { value: "de", label: "German" },
  { value: "it", label: "Italian" },
  { value: "pt", label: "Portuguese" },
  { value: "nl", label: "Dutch" },
  { value: "pl", label: "Polish" },
  { value: "sv", label: "Swedish" },
  { value: "ru", label: "Russian" },
  { value: "ar", label: "Arabic" },
  { value: "hi", label: "Hindi" },
  { value: "ja", label: "Japanese" },
  { value: "ko", label: "Korean" },
  { value: "zh", label: "Chinese" },
];

const LABELS: Record<string, string> = {
  "playback.autoplay_next": "Autoplay next episode",
  "playback.resume_behaviour": "When resuming",
  "playback.default_volume": "Default volume",
  "subtitles.default_mode": "Subtitle mode",
  "subtitles.preferred_language": "Preferred subtitle language",
  "subtitles.prefer_forced": "Prefer forced subtitles",
};

const HINTS: Record<string, string> = {
  "playback.autoplay_next": "Start the next episode when one finishes.",
  "playback.resume_behaviour": "What to do when you open something you've already started.",
  "playback.default_volume": "The volume the player starts at.",
  "subtitles.default_mode": "When subtitles turn on automatically.",
  "subtitles.preferred_language": "Used to pick a subtitle track when one is available.",
  "subtitles.prefer_forced": "Prefer forced tracks for foreign-language dialogue.",
};

/** Human label for a preference key; falls back to the raw key (a new
 *  backend preference is shown, never hidden). */
export function preferenceLabel(key: string): string {
  return LABELS[key] ?? key;
}

/** Optional helper text for a preference key. */
export function preferenceHint(key: string): string | undefined {
  return HINTS[key];
}

/** Human label for a preference section; falls back to the raw value. */
export function sectionLabel(section: string): string {
  switch (section) {
    case "playback":
      return "Playback";
    case "subtitles":
      return "Subtitles";
    case "accessibility":
      return "Accessibility";
    default:
      return section;
  }
}

/** A preference value's effective source label. */
export function sourceLabel(source: string): string {
  return source === "profile" ? "Your choice" : "Default";
}
