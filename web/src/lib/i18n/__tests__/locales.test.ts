import { describe, expect, it, beforeEach, vi } from "vitest";
import {
  applyDocumentLocale,
  baseLanguageTag,
  directionFor,
  matchAcceptLanguage,
  matchLocale,
  readLocaleBootPayload,
  resolveBootLocale,
  resolveLocale,
  resolveLocaleWithSource,
  SUPPORTED_LOCALES,
} from "@/lib/i18n/locales";
import { stringsForLocale } from "@/lib/strings";

const CORE_KEYS = ["fr", "de", "ar", "es", "pt"] as const;

/** Invoke every interpolation function leaf with representative arguments and
 *  assert it returns a string. */
function exerciseStringFunctions(value: unknown): number {
  if (typeof value === "function") {
    const argumentSets = [
      Array.from({ length: value.length }, () => 1),
      Array.from({ length: value.length }, () => "Sample"),
      Array.from({ length: value.length }, () => ["Sample"]),
    ];
    let lastError: unknown = new Error("no argument pattern produced a string");
    let succeeded = false;
    for (const args of argumentSets) {
      try {
        const result: unknown = Reflect.apply(value, undefined, args);
        if (typeof result === "string") {
          succeeded = true;
          break;
        }
        lastError = new Error(`expected a string, received ${typeof result}`);
      } catch (error) {
        lastError = error;
      }
    }
    if (!succeeded) throw lastError;
    return 1;
  }
  if (Array.isArray(value)) {
    return value.reduce<number>((count, entry) => count + exerciseStringFunctions(entry), 0);
  }
  if (typeof value === "object" && value !== null) {
    return Object.values(value).reduce<number>(
      (count, entry) => count + exerciseStringFunctions(entry),
      0,
    );
  }
  return 0;
}

beforeEach(() => {
  delete window.__MARINER_LOCALE__;
});

describe("supported locale metadata", () => {
  it("ships English, French, German, Arabic, Spanish, and Portuguese", () => {
    expect(SUPPORTED_LOCALES.map((locale) => locale.code)).toEqual([
      "en",
      "fr",
      "de",
      "ar",
      "es",
      "pt",
    ]);
  });

  it("marks Arabic as right-to-left and the rest as left-to-right", () => {
    expect(directionFor("ar")).toBe("rtl");
    for (const code of ["en", "fr", "de", "es", "pt"] as const) {
      expect(directionFor(code)).toBe("ltr");
    }
  });
});

describe("locale resolution", () => {
  it("takes the base language subtag from regional tags", () => {
    expect(baseLanguageTag("fr-CA")).toBe("fr");
    expect(baseLanguageTag("ar_SA")).toBe("ar");
    expect(matchLocale("de-AT")).toBe("de");
    expect(matchLocale("ja")).toBeNull();
  });

  it("honours profile override before device and server default", () => {
    expect(
      resolveLocale({
        profileLanguage: "ar",
        acceptLanguage: "fr-FR,fr;q=0.9",
        serverDefault: "de",
      }),
    ).toBe("ar");
    expect(resolveLocaleWithSource({ profileLanguage: "ar", acceptLanguage: "fr" })).toEqual({
      locale: "ar",
      dir: "rtl",
      source: "profile",
    });
  });

  it("auto-detects the device language with Accept-Language weights and q=0", () => {
    expect(matchAcceptLanguage("fr-CA,fr;q=0.9,en;q=0.8")).toBe("fr");
    expect(matchAcceptLanguage("de;q=0.4, es;q=0.9, en;q=0.7")).toBe("es");
    expect(matchAcceptLanguage("pt;q=0, ja;q=0.9")).toBeNull();
    expect(
      resolveLocaleWithSource({
        profileLanguage: "",
        acceptLanguage: "de-DE,de;q=0.9,en;q=0.8",
        serverDefault: "fr",
      }),
    ).toEqual({ locale: "de", dir: "ltr", source: "device" });
  });

  it("ignores malformed and out-of-range Accept-Language quality values", () => {
    expect(matchAcceptLanguage("fr;q=abc,de;q=0.8")).toBe("de");
    expect(matchAcceptLanguage("fr;q=2,de;q=0.8")).toBe("de");
    expect(matchAcceptLanguage("fr;q=-1,de;q=0.8")).toBe("de");
    expect(matchAcceptLanguage("fr;q=abc")).toBeNull();
  });

  it("falls back to the server default, then English for unsupported values", () => {
    expect(
      resolveLocale({ profileLanguage: "ja", acceptLanguage: "ja-JP", serverDefault: "pt" }),
    ).toBe("pt");
    expect(
      resolveLocaleWithSource({ profileLanguage: "", acceptLanguage: "", serverDefault: "pt" }),
    ).toEqual({ locale: "pt", dir: "ltr", source: "server" });
    expect(
      resolveLocaleWithSource({ profileLanguage: "ja", acceptLanguage: "ja", serverDefault: "xx" }),
    ).toEqual({ locale: "en", dir: "ltr", source: "fallback" });
  });

  it("reads the boot payload written before the SPA module", () => {
    window.__MARINER_LOCALE__ = {
      serverDefault: "es",
      acceptLanguage: "de-DE",
      profileLanguage: "ar",
    };
    expect(readLocaleBootPayload()).toEqual({
      serverDefault: "es",
      acceptLanguage: "de-DE",
      profileLanguage: "ar",
    });
    expect(resolveBootLocale()).toEqual({ locale: "ar", dir: "rtl", source: "profile" });
  });
});

describe("document lang/dir handling", () => {
  it("applies lang, dir, and locale metadata for Arabic and back to English", () => {
    const root = document.createElement("div");
    expect(applyDocumentLocale("ar", root)).toBe("rtl");
    expect(root.lang).toBe("ar");
    expect(root.dir).toBe("rtl");
    expect(root.dataset.locale).toBe("ar");

    expect(applyDocumentLocale("fr", root)).toBe("ltr");
    expect(root.lang).toBe("fr");
    expect(root.dir).toBe("ltr");
    expect(root.dataset.locale).toBe("fr");
  });
});

describe("translated bundles", () => {
  it("translate core UI copy for every shipped non-English locale", () => {
    const english = stringsForLocale("en");
    for (const locale of CORE_KEYS) {
      const localized = stringsForLocale(locale);
      expect(localized.brand.tagline).not.toBe(english.brand.tagline);
      expect(localized.common.cancel).not.toBe(english.common.cancel);
      expect(localized.shell.nav.home).not.toBe(english.shell.nav.home);
      expect(localized.profile.preferences.labels["interface.language"]).not.toBe(
        english.profile.preferences.labels["interface.language"],
      );
      expect(localized.settings.settings.defaultLanguage).not.toBe(
        english.settings.settings.defaultLanguage,
      );
    }
  });

  it("translates Arabic strings and preserves interpolation", () => {
    const arabic = stringsForLocale("ar");
    expect(arabic.shell.nav.home).toBe("الرئيسية");
    expect(arabic.profile.preferences.labels["interface.language"]).toBe("لغة الواجهة");
    expect(arabic.home.welcomeByName("سارة")).toContain("سارة");
    expect(arabic.profile.preferences.sections.interface).toBe("الواجهة");
  });

  it("uses the Arabic media catalog terminology throughout navigation and details", () => {
    const ar = stringsForLocale("ar");
    expect(ar.shell.nav.genres).toBe("التصنيفات");
    expect(ar.detail.genres).toBe("التصنيفات");
    expect(ar.genresList.title).toBe("التصنيفات");
  });

  it.each(CORE_KEYS)("localizes playback explanations and specialist controls in %s", (code) => {
    const locale = stringsForLocale(code);
    const en = stringsForLocale("en");
    expect(locale.admin.users.newUserTitle).not.toBe(en.admin.users.newUserTitle);
    for (const key of [
      "transcodeReason", "reasonDirectSupported", "reasonRemuxContainer", "reasonHighBitDepth",
      "reasonCodecUnsupported", "reasonContainerUnsupported", "reasonProbeUnavailable",
      "reasonPartySession", "reasonPlaybackError",
      "subtitleNotSupported", "subtitleBurnIn", "subtitleTextGroup",
      "subtitleImageGroup", "subtitleImageHint", "subtitleClearSharedBurn",
    ] as const) {
      expect(locale.player[key].trim()).not.toBe("");
      expect(locale.player[key]).not.toBe(en.player[key]);
    }
  });

  it("executes every interpolation function in every shipped locale", () => {
    for (const locale of SUPPORTED_LOCALES) {
      expect(exerciseStringFunctions(stringsForLocale(locale.code))).toBeGreaterThan(0);
    }
  });

  it("resolves the boot payload and document language when the strings module loads", async () => {
    const previousPayload = window.__MARINER_LOCALE__;
    const root = document.documentElement;
    const previousLang = root.lang;
    const previousDir = root.dir;
    const previousLocale = root.dataset.locale;
    try {
      window.__MARINER_LOCALE__ = {
        profileLanguage: "ar",
        acceptLanguage: "fr",
        serverDefault: "de",
      };
      vi.resetModules();
      const loaded = await import("@/lib/strings");
      expect(loaded.activeLocale).toBe("ar");
      expect(loaded.activeDirection).toBe("rtl");
      expect(root.lang).toBe("ar");
      expect(root.dir).toBe("rtl");
      expect(root.dataset.locale).toBe("ar");
    } finally {
      root.lang = previousLang;
      root.dir = previousDir;
      if (previousLocale === undefined) delete root.dataset.locale;
      else root.dataset.locale = previousLocale;
      if (previousPayload === undefined) delete window.__MARINER_LOCALE__;
      else window.__MARINER_LOCALE__ = previousPayload;
      vi.resetModules();
    }
  });
});
