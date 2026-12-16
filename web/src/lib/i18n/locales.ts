/** Supported UI locales, direction metadata, boot-payload resolution, and the
 *  document-level `lang`/`dir` contract. Pure logic has no React dependency so
 *  it can be unit-tested directly. */

export type LocaleCode = "en" | "fr" | "de" | "ar" | "es" | "pt";
export type LocaleDirection = "ltr" | "rtl";

export interface LocaleMeta {
  code: LocaleCode;
  /** Endonym shown in the language pickers. */
  nativeName: string;
  dir: LocaleDirection;
}

export const DEFAULT_LOCALE: LocaleCode = "en";

export const SUPPORTED_LOCALES: readonly LocaleMeta[] = [
  { code: "en", nativeName: "English", dir: "ltr" },
  { code: "fr", nativeName: "Français", dir: "ltr" },
  { code: "de", nativeName: "Deutsch", dir: "ltr" },
  { code: "ar", nativeName: "العربية", dir: "rtl" },
  { code: "es", nativeName: "Español", dir: "ltr" },
  { code: "pt", nativeName: "Português", dir: "ltr" },
];

/** Payload written by `/api/v1/locale/boot.js` before the SPA module runs. */
export interface LocaleBootPayload {
  serverDefault: string;
  acceptLanguage: string;
  profileLanguage: string;
}

declare global {
  interface Window {
    __MARINER_LOCALE__?: Partial<LocaleBootPayload>;
  }
}

/** Lowercase base language subtag from a BCP 47 tag (`fr-CA` → `fr`). */
export function baseLanguageTag(tag: string): string {
  const base = tag.trim().toLowerCase().split(/[-_]/, 1)[0];
  return base ?? "";
}

export function isLocaleCode(value: string): value is LocaleCode {
  return SUPPORTED_LOCALES.some((meta) => meta.code === value);
}

export function localeMeta(code: LocaleCode): LocaleMeta {
  const meta = SUPPORTED_LOCALES.find((entry) => entry.code === code);
  return (
    meta ??
    SUPPORTED_LOCALES.find((entry) => entry.code === DEFAULT_LOCALE) ??
    SUPPORTED_LOCALES[0]
  );
}

export function directionFor(code: LocaleCode): LocaleDirection {
  return localeMeta(code).dir;
}

/** Resolve a single language tag (regional variants accepted) to a shipped locale. */
export function matchLocale(tag: string): LocaleCode | null {
  const base = baseLanguageTag(tag);
  return isLocaleCode(base) ? base : null;
}

interface WeightedTag {
  locale: LocaleCode;
  quality: number;
  order: number;
}

/** Pick the highest-weighted supported locale from an `Accept-Language` header.
 *  Regional variants map to their base locale; `q=0` and malformed entries are
 *  ignored. Ties keep header order. */
export function matchAcceptLanguage(header: string): LocaleCode | null {
  const candidates: WeightedTag[] = [];
  header.split(",").forEach((segment, order) => {
    const parts = segment.split(";").map((part) => part.trim());
    const tag = parts[0] ?? "";
    if (tag === "" || tag === "*") return;
    const locale = matchLocale(tag);
    if (locale === null) return;
    let quality = 1;
    for (const param of parts.slice(1)) {
      if (!param.toLowerCase().startsWith("q=")) continue;
      const parsed = Number(param.slice(2));
      if (!Number.isFinite(parsed) || parsed < 0 || parsed > 1) return;
      quality = parsed;
    }
    if (quality <= 0) return;
    candidates.push({ locale, quality, order });
  });
  candidates.sort((a, b) => b.quality - a.quality || a.order - b.order);
  return candidates[0]?.locale ?? null;
}

export type LocaleSource = "profile" | "device" | "server" | "fallback";

export interface LocaleResolution {
  locale: LocaleCode;
  dir: LocaleDirection;
  source: LocaleSource;
}

export interface LocaleInputs {
  profileLanguage?: string | null;
  acceptLanguage?: string | null;
  serverDefault?: string | null;
}

/** Precedence: profile override → device Accept-Language → server default →
 *  English fallback. Unsupported values fall through to the next layer. */
export function resolveLocaleWithSource(inputs: LocaleInputs): LocaleResolution {
  const profile = inputs.profileLanguage ? matchLocale(inputs.profileLanguage) : null;
  if (profile !== null) {
    return { locale: profile, dir: directionFor(profile), source: "profile" };
  }
  const device = inputs.acceptLanguage ? matchAcceptLanguage(inputs.acceptLanguage) : null;
  if (device !== null) {
    return { locale: device, dir: directionFor(device), source: "device" };
  }
  const server = inputs.serverDefault ? matchLocale(inputs.serverDefault) : null;
  if (server !== null) {
    return { locale: server, dir: directionFor(server), source: "server" };
  }
  return { locale: DEFAULT_LOCALE, dir: directionFor(DEFAULT_LOCALE), source: "fallback" };
}

export function resolveLocale(inputs: LocaleInputs): LocaleCode {
  return resolveLocaleWithSource(inputs).locale;
}

export function readLocaleBootPayload(): LocaleBootPayload {
  if (typeof window === "undefined") {
    return { serverDefault: "", acceptLanguage: "", profileLanguage: "" };
  }
  const raw = window.__MARINER_LOCALE__;
  return {
    serverDefault: typeof raw?.serverDefault === "string" ? raw.serverDefault : "",
    acceptLanguage: typeof raw?.acceptLanguage === "string" ? raw.acceptLanguage : "",
    profileLanguage: typeof raw?.profileLanguage === "string" ? raw.profileLanguage : "",
  };
}

export function resolveBootLocale(): LocaleResolution {
  return resolveLocaleWithSource(readLocaleBootPayload());
}

/** Apply the resolved locale to `<html lang dir>`; idempotent and DOM-injectable
 *  for tests. Returns the applied direction. */
export function applyDocumentLocale(
  locale: LocaleCode,
  root: HTMLElement = document.documentElement,
): LocaleDirection {
  const dir = directionFor(locale);
  root.lang = locale;
  root.dir = dir;
  root.dataset.locale = locale;
  return dir;
}
