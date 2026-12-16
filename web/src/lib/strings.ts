/** All shipped catalogs are complete; fallback happens only during locale selection. */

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

export function stringsForLocale(locale: LocaleCode): Strings {
  return bundles[locale];
}

/** Server vocabularies may grow independently of the bundled UI. */
export function localizedLabel(labels: Readonly<Record<string, string>>, key: string, fallback = key): string {
  return Object.hasOwn(labels, key) ? labels[key] : fallback;
}

export const activeLocaleResolution: LocaleResolution = resolveBootLocale();
export const activeLocale: LocaleCode = activeLocaleResolution.locale;
export const activeDirection = applyDocumentLocale(activeLocale);
export const strings: Strings = stringsForLocale(activeLocale);
