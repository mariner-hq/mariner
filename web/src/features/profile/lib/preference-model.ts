/** Preference presentation model: a preference's `kind` maps to a control, a
 *  key to its label/hint/options. Unknown keys still render (raw fallback). */

import { strings } from "@/lib/strings";
import { languageOptions } from "@/lib/media-codes";
import { SUPPORTED_LOCALES } from "@/lib/i18n/locales";
import type { components } from "@/types/api";

export type PreferenceValueResponse = components["schemas"]["PreferenceValueResponse"];
export type Preference = PreferenceValueResponse;

export const INTERFACE_LANGUAGE_KEY = "interface.language";

export type PreferenceControl = "switch" | "slider" | "range" | "select" | "language";

export function controlForKind(kind: string): PreferenceControl {
  switch (kind) {
    case "bool":
      return "switch";
    case "percent":
      return "slider";
    case "int":
      return "range";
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

/** Friendly labels for known `oneof` tokens; the allowed tokens come from the
 *  server (`PreferenceValueResponse.options`), so unknown ones fall back to the
 *  raw token. */
const TOKEN_LABELS: Record<string, string> = {
  ...strings.profile.preferences.tokenLabels,
};

/** Build the select options from the server's token list; none when missing. */
export function oneOfOptions(tokens: readonly string[] | undefined): PreferenceOption[] {
  return (tokens ?? []).map((token) => ({ value: token, label: TOKEN_LABELS[token] ?? token }));
}

export function mediaLanguageOptions(key: string, value: string): PreferenceOption[] {
  const { sourceDefault, none } = strings.profile.languages;
  const label = key === "playback.preferred_audio_language" ? sourceDefault : none;
  const options = [{ value: "", label }, ...languageOptions];
  if (!options.some((entry) => entry.value === value)) options.push({ value, label: value });
  return options;
}

/** Interface-language choices: "Match my device" plus the shipped locales. */
export const INTERFACE_LANGUAGE_OPTIONS: PreferenceOption[] = [
  { value: "", label: strings.profile.preferences.matchDevice },
  ...SUPPORTED_LOCALES.map((meta) => ({ value: meta.code, label: meta.nativeName })),
];

const LABELS: Record<string, string> = {
  ...strings.profile.preferences.labels,
};

const HINTS: Record<string, string> = {
  ...strings.profile.preferences.hints,
};

const UNITS: Record<string, string> = {
  ...strings.profile.preferences.units,
};

const SECTION_LABELS: Record<string, string> = {
  ...strings.profile.preferences.sections,
};

/** Human label for a preference key, falling back to the raw key so a new
 *  backend preference is shown, never hidden. */
export function preferenceLabel(key: string): string {
  return LABELS[key] ?? key;
}

export function preferenceHint(key: string): string | undefined {
  return HINTS[key];
}

export function preferenceSuffix(key: string): string {
  return UNITS[key] ?? "";
}

export function sectionLabel(section: string): string {
  return SECTION_LABELS[section] ?? section;
}

export function sourceLabel(source: string): string {
  return source === "profile"
    ? strings.profile.preferences.sourceProfile
    : strings.profile.preferences.sourceDefault;
}
