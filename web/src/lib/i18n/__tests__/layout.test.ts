import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { applyDocumentLocale } from "@/lib/i18n/locales";

const webRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");

describe("RTL layout readiness", () => {
  it("boots the locale payload before the SPA module and sets initial lang/dir", () => {
    const html = readFileSync(resolve(webRoot, "index.html"), "utf8");
    expect(html).toContain('<html lang="en" dir="ltr">');
    const localeBoot = html.indexOf("/api/v1/locale/boot.js");
    const spaModule = html.indexOf("/src/main.tsx");
    expect(localeBoot).toBeGreaterThan(-1);
    expect(spaModule).toBeGreaterThan(localeBoot);
  });

  it("ships RTL selectors and logical-direction shell offsets", () => {
    const css = readFileSync(resolve(webRoot, "src/index.css"), "utf8");
    expect(css).toContain(":dir(rtl)");
    expect(css).toContain(":lang(ar)");
    expect(css).toContain("inset-inline-start");
  });

  it("flips the document direction for Arabic and restores LTR afterwards", () => {
    const previousLang = document.documentElement.lang;
    const previousDir = document.documentElement.dir;
    const previousLocale = document.documentElement.dataset.locale;
    try {
      applyDocumentLocale("ar");
      expect(document.documentElement.lang).toBe("ar");
      expect(document.documentElement.dir).toBe("rtl");
      applyDocumentLocale("en");
      expect(document.documentElement.dir).toBe("ltr");
    } finally {
      document.documentElement.lang = previousLang;
      document.documentElement.dir = previousDir;
      if (previousLocale === undefined) delete document.documentElement.dataset.locale;
      else document.documentElement.dataset.locale = previousLocale;
    }
  });
});
