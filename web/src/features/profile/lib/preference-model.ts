/**
 * Preference presentation model: maps a registry preference's
 * `kind` to a control, and a key to its label/hint/options. The server is the
 * source of truth for what a preference accepts — this module only decides how
 * to draw it. An unknown key still renders (falling back to the raw key) so a
 * new backend preference can never disappear from the page.
 */

import { strings } from "@/lib/strings";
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

/** Friendly labels for known `oneof` tokens. The allowed tokens themselves
 *  come from the server (`PreferenceValueResponse.options`); this only maps
 *  them to copy, falling back to the raw token when unknown. */
const TOKEN_LABELS: Record<string, string> = {
  ask: "Ask every time",
  resume: "Resume automatically",
  restart: "Restart from the beginning",
  off: "Off",
  always: "Always on",
  foreign_audio: "For foreign audio only",
};

/** Build the select options for a `oneof` preference from the server's
 *  registry-sourced token list. An unknown token still renders (raw label);
 *  a missing list (older snapshot) yields no options. */
export function oneOfOptions(tokens: readonly string[] | undefined): PreferenceOption[] {
  return (tokens ?? []).map((token) => ({ value: token, label: TOKEN_LABELS[token] ?? token }));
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
  ...strings.profile.preferences.labels,
};

const HINTS: Record<string, string> = {
  ...strings.profile.preferences.hints,
};

const SECTION_LABELS: Record<string, string> = {
  ...strings.profile.preferences.sections,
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
  return SECTION_LABELS[section] ?? section;
}

/** A preference value's effective source label. */
export function sourceLabel(source: string): string {
  return source === "profile"
    ? strings.profile.preferences.sourceProfile
    : strings.profile.preferences.sourceDefault;
}
