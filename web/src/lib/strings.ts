/** Resolved localized strings: the rest of the app imports this singleton and
 *  never branches on the active locale. Each shipped locale overlays its
 *  translated bundle on the English source so a missing leaf falls back to
 *  English instead of rendering a blank label. */

import { enStrings, type Strings } from "@/lib/i18n/en";
import type { LocaleBundle } from "@/lib/i18n/bundle";
import { arStrings } from "@/lib/i18n/ar";
import { deStrings } from "@/lib/i18n/de";
import { esStrings } from "@/lib/i18n/es";
import { frStrings } from "@/lib/i18n/fr";
import { ptStrings } from "@/lib/i18n/pt";
import {
  applyDocumentLocale,
  resolveBootLocale,
  type LocaleCode,
  type LocaleResolution,
} from "@/lib/i18n/locales";

export type { Strings };

const bundles: Record<LocaleCode, LocaleBundle> = {
  en: enStrings,
  fr: frStrings,
  de: deStrings,
  ar: arStrings,
  es: esStrings,
  pt: ptStrings,
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function cloneValue(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(cloneValue);
  if (isRecord(value)) {
    const copy: Record<string, unknown> = {};
    for (const [key, entry] of Object.entries(value)) copy[key] = cloneValue(entry);
    return copy;
  }
  return value;
}

function mergeInto(base: Record<string, unknown>, override: object): Record<string, unknown> {
  const result: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(base)) result[key] = cloneValue(value);
  for (const [key, value] of Object.entries(override)) {
    const current = result[key];
    if (isRecord(current) && isRecord(value)) {
      result[key] = mergeInto(current, value);
    } else if (value !== undefined) {
      result[key] = value;
    }
  }
  return result;
}

/** Build the complete string table for a locale without touching module state;
 *  used by the active app and by locale tests. */
export function stringsForLocale(locale: LocaleCode): Strings {
  if (locale === "en") return enStrings;
  return mergeInto(enStrings, bundles[locale]) as unknown as Strings;
}

export const activeLocaleResolution: LocaleResolution = resolveBootLocale();
export const activeLocale: LocaleCode = activeLocaleResolution.locale;
export const activeDirection = applyDocumentLocale(activeLocale);
export const strings: Strings = stringsForLocale(activeLocale);
