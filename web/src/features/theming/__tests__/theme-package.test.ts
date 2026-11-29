import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { applyTheme } from "@/features/theming/lib/apply";
import { resolveTheme } from "@/features/theming/lib/resolve";
import contract from "@/features/theming/lib/theme-contract";
import {
  CARD_ROLES,
  CHROME_ROLES,
  CONTENT_ROLES,
  DEFAULT_LAYOUT,
  DENSITY_ROLES,
  FOCUS_ROLES,
  HERO_ROLES,
  MOTION_ROLES,
  NAV_ROLES,
  NAV_SET_ROLES,
  TARGET_ROLES,
  THEME_SCHEMA_VERSION,
  TYPE_SCALE_ROLES,
  ThemeError,
  isResolvedTheme,
  parseThemePackage,
  validateThemePackage,
  type ThemePackage,
} from "@/features/theming/lib/schema";

const REPO_ROOT = path.resolve(process.cwd(), "..");
const THEME_FILE = path.join(REPO_ROOT, "themes", "mariner-dark.json");
const CSS_FILE = path.join(process.cwd(), "src", "index.css");

/** Geometry owned by a layout role, not a theme token. */
const LAYOUT_OWNED_TOKENS = new Set([
  "spacing",
  "content-max",
  "focus-width",
  "focus-offset",
  "type-scale-factor",
]);

function readBuiltin(): ThemePackage {
  return parseThemePackage(readFileSync(THEME_FILE, "utf8"));
}

/** The `--theme-*` declarations in `index.css`'s `:root` block. */
function cssRootTokens(): Record<string, string> {
  const css = readFileSync(CSS_FILE, "utf8");
  const root = css.split(":root {")[1]?.split("\n}")[0] ?? "";
  const tokens: Record<string, string> = {};
  const pattern = /--theme-([a-z0-9-]+)\s*:\s*([^;]+);/g;
  for (const match of root.matchAll(pattern)) {
    tokens[match[1]] = match[2].trim().replace(/\s+/g, " ");
  }
  return tokens;
}

function normalize(tokens: Record<string, string>): Record<string, string> {
  return Object.fromEntries(
    Object.entries(tokens).map(([key, value]) => [key, value.trim().replace(/\s+/g, " ")]),
  );
}

function relativeLuminance(hex: string): number {
  const value = hex.replace("#", "");
  const channels = [0, 2, 4].map((offset) => {
    const channel = Number.parseInt(value.slice(offset, offset + 2), 16) / 255;
    return channel <= 0.03928 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
}

/** WCAG 2.x contrast ratio for two `#rrggbb` colours. */
function contrastRatio(a: string, b: string): number {
  const [light, dark] = [relativeLuminance(a), relativeLuminance(b)].sort((x, y) => y - x);
  return (light + 0.05) / (dark + 0.05);
}

describe("mariner-dark theme package", () => {
  it("matches the shared cross-language contract", () => {
    expect(THEME_SCHEMA_VERSION).toBe(contract.schema);
    expect(NAV_ROLES).toEqual(contract.enums.nav);
    expect(NAV_SET_ROLES).toEqual(contract.enums.navSet);
    expect(TARGET_ROLES).toEqual(contract.enums.targets);
    expect(DENSITY_ROLES).toEqual(contract.enums.density);
    expect(CONTENT_ROLES).toEqual(contract.enums.content);
    expect(HERO_ROLES).toEqual(contract.enums.hero);
    expect(CARD_ROLES).toEqual(contract.enums.cards);
    expect(MOTION_ROLES).toEqual(contract.enums.motion);
    expect(CHROME_ROLES).toEqual(contract.enums.chrome);
    expect(FOCUS_ROLES).toEqual(contract.enums.focus);
    expect(TYPE_SCALE_ROLES).toEqual(contract.enums.typeScale);
    expect(Object.keys(DEFAULT_LAYOUT)).toEqual(contract.layoutRoles);
  });

  it("is a complete mirror of the CSS token layer", () => {
    const theme = readBuiltin();
    const css = normalize(cssRootTokens());
    const tokenCss = Object.fromEntries(
      Object.entries(css).filter(
        ([key]) => !LAYOUT_OWNED_TOKENS.has(key) && !key.startsWith("shell-"),
      ),
    );
    expect(theme.tokens).toEqual(tokenCss);
    expect(Object.keys(theme.tokens).length).toBeGreaterThan(100);
    for (const key of LAYOUT_OWNED_TOKENS) expect(theme.tokens[key]).toBeUndefined();
    expect(Object.keys(theme.tokens).some((key) => key.startsWith("shell-"))).toBe(false);
  });

  it("declares the chrome and hero overrides on every built-in", () => {
    const files = readdirSync(path.join(REPO_ROOT, "themes")).filter(
      (file) => file.endsWith(".json") && file !== "contract.json",
    );
    for (const file of files) {
      const pkg = parseThemePackage(readFileSync(path.join(REPO_ROOT, "themes", file), "utf8"));
      for (const key of [
        "chrome-scrim",
        "hero-button-bg",
        "hero-button-border",
        "hero-button-bg-hover",
        "hero-button-border-hover",
      ]) {
        expect(pkg.tokens[key], `${file}: ${key}`).toBeDefined();
      }
    }
    const css = readFileSync(CSS_FILE, "utf8");
    expect(css).toContain(".chrome-scrim");
    expect(css).toContain(".hero-action");
  });

  it("validates every built-in package against the token layer", () => {
    const css = normalize(cssRootTokens());
    const files = readdirSync(path.join(REPO_ROOT, "themes")).filter((file) => file.endsWith(".json") && file !== "contract.json");
    expect(files.length).toBeGreaterThanOrEqual(10);
    for (const file of files) {
      const raw = readFileSync(path.join(REPO_ROOT, "themes", file), "utf8");
      const pkg = parseThemePackage(raw);
      for (const key of Object.keys(pkg.tokens)) {
        expect(css[key], `${file}: unknown token ${key}`).toBeDefined();
      }
    }
  });

  it("resolves to the expected default layout", () => {
    const resolved = resolveTheme(readBuiltin());
    expect(resolved.id).toBe("mariner-dark");
    expect(resolved.layout).toEqual({
      nav: "rail",
      navSet: "full",
      targets: "standard",
      density: "comfortable",
      content: "wide",
      hero: "cinema",
      cards: "poster",
      motion: "full",
      chrome: "glass",
      focus: "subtle",
      typeScale: "standard",
    });
    expect(resolved.capabilities.showRatingText).toBe(true);
  });

  it("applies tokens and layout roles to a root element", () => {
    const theme = resolveTheme(readBuiltin());
    const root = document.createElement("div");

    applyTheme(theme, root);

    expect(root.dataset.theme).toBe("mariner-dark");
    expect(root.dataset.colorScheme).toBe("dark");
    expect(root.dataset.nav).toBe("rail");
    expect(root.dataset.navSet).toBe("full");
    expect(root.dataset.targets).toBe("standard");
    expect(root.dataset.density).toBe("comfortable");
    expect(root.dataset.typeScale).toBe("standard");
    expect(root.style.getPropertyValue("--theme-surface-container-high")).toBe("#2a2a2b");
    expect(root.style.getPropertyValue("--theme-spacing")).toBe("");
  });

  it("applies and removes a server-sanitized power-CSS layer", () => {
    const resolved = resolveTheme(readBuiltin());
    const root = document.createElement("div");
    document.body.appendChild(root);

    applyTheme({ ...resolved, css: 'html[data-theme="mariner-dark"] body{color:red;}' }, root);
    const style = document.getElementById("theme-power-css");
    expect(style?.textContent).toContain("color:red");

    applyTheme(resolved, root);
    expect(document.getElementById("theme-power-css")).toBeNull();
    root.remove();
  });

  it("clears stale tokens when switching to a leaner package", () => {
    const root = document.createElement("div");
    const first = resolveTheme(
      validateThemePackage({
        schema: 1,
        id: "first",
        name: "First",
        tokens: { surface: "#111", accent: "#222" },
      }),
    );
    const second = resolveTheme(
      validateThemePackage({
        schema: 1,
        id: "second",
        name: "Second",
        tokens: { surface: "#333" },
      }),
    );

    applyTheme(first, root);
    applyTheme(second, root);

    expect(root.style.getPropertyValue("--theme-surface")).toBe("#333");
    expect(root.style.getPropertyValue("--theme-accent")).toBe("");
  });

  it("keeps active-navigation text above AA contrast in every built-in", () => {
    const files = readdirSync(path.join(REPO_ROOT, "themes")).filter((file) => file.endsWith(".json") && file !== "contract.json");
    const packages = Object.fromEntries(
      files.map((file) => {
        const pkg = parseThemePackage(readFileSync(path.join(REPO_ROOT, "themes", file), "utf8"));
        return [pkg.id, pkg];
      }),
    );
    for (const pkg of Object.values(packages)) {
      const resolved = resolveTheme(pkg, packages);
      const accent = resolved.tokens["accent-sea-glass"];
      const onAccent = resolved.tokens["on-primary"];
      expect(accent, `${pkg.id}: accent-sea-glass`).toBeDefined();
      expect(onAccent, `${pkg.id}: on-primary`).toBeDefined();
      expect(
        contrastRatio(accent, onAccent),
        `${pkg.id}: ${onAccent} on ${accent}`,
      ).toBeGreaterThanOrEqual(4.5);
    }
  });
});

describe("theme package validation", () => {
  const minimal = { schema: 1, id: "test", name: "Test" };

  it("accepts a minimal package", () => {
    const theme = validateThemePackage(minimal);
    expect(theme.id).toBe("test");
    expect(theme.tokens).toEqual({});
  });

  it("rejects an unsupported schema", () => {
    expect(() => validateThemePackage({ ...minimal, schema: 2 })).toThrow(ThemeError);
  });

  it("rejects unknown top-level fields", () => {
    expect(() => validateThemePackage({ ...minimal, extra: true })).toThrow(/unknown package field/);
  });

  it("rejects unknown layout roles", () => {
    expect(() => validateThemePackage({ ...minimal, layout: { nav: "carousel" } })).toThrow(
      /layout.nav/,
    );
  });

  it("enforces the same caps as the server", () => {
    const longId = { ...minimal, id: "a".repeat(65) };
    expect(() => validateThemePackage(longId)).toThrow(/at most 64/);

    const longKey = {
      ...minimal,
      tokens: { ["a".repeat(65)]: "#000" },
    };
    expect(() => validateThemePackage(longKey)).toThrow(/invalid token name/);

    const tooMany = {
      ...minimal,
      tokens: Object.fromEntries(
        Array.from({ length: 513 }, (_, index) => [`t${index}`, "#000"]),
      ),
    };
    expect(() => validateThemePackage(tooMany)).toThrow(/at most 512 tokens/);

    const huge = {
      ...minimal,
      tokens: Object.fromEntries(
        Array.from({ length: 512 }, (_, index) => [`t${index}`, `#${"a".repeat(200)}`]),
      ),
    };
    expect(() => parseThemePackage(JSON.stringify(huge))).toThrow(/at most 65536 bytes/);
  });

  it("rejects external image references", () => {
    for (const value of ["image-set('//host/x.png' 1x)", "-webkit-image-set('//host/x.png' 1x)"]) {
      expect(() => validateThemePackage({ ...minimal, tokens: { logo: value } })).toThrow(
        /forbidden reference/,
      );
    }
  });

  it("rejects unsafe token references", () => {
    expect(() =>
      validateThemePackage({
        ...minimal,
        tokens: { background: "url(/evil.png)" },
      }),
    ).toThrow(/forbidden reference/);
  });

  it("rejects a token value with statement characters", () => {
    expect(() =>
      validateThemePackage({ ...minimal, tokens: { background: "red; } body { display:none" } }),
    ).toThrow(/unsupported characters/);
  });

  it("rejects a package that extends itself", () => {
    expect(() => validateThemePackage({ ...minimal, extends: "test" })).toThrow(/cannot extend/);
  });

  it("rejects layout-owned values in the token map", () => {
    expect(() =>
      validateThemePackage({ ...minimal, tokens: { spacing: "0.3rem" } }),
    ).toThrow(/layout-owned/);
    expect(() =>
      validateThemePackage({ ...minimal, tokens: { "shell-nav-expanded": "20rem" } }),
    ).toThrow(/layout-owned/);
  });
});

describe("resolveTheme", () => {
  const parent = validateThemePackage({
    schema: 1,
    id: "parent",
    name: "Parent",
    tokens: { surface: "#111", accent: "#222" },
    layout: { nav: "rail", density: "compact", typeScale: "large" },
    capabilities: { showRatingText: false },
  });
  const child = validateThemePackage({
    schema: 1,
    id: "child",
    name: "Child",
    extends: "parent",
    tokens: { accent: "#333" },
    layout: { nav: "tiles" },
  });

  it("merges parent tokens and child overrides", () => {
    const resolved = resolveTheme(child, { parent });
    expect(resolved.tokens).toEqual({ surface: "#111", accent: "#333" });
    expect(resolved.layout.nav).toBe("tiles");
    expect(resolved.layout.density).toBe("compact");
    expect(resolved.layout.typeScale).toBe("large");
    expect(resolved.capabilities.showRatingText).toBe(false);
  });

  it("rejects an unknown parent", () => {
    expect(() => resolveTheme(child)).toThrow(/unknown theme parent/);
  });

  it("rejects an extends cycle", () => {
    const a = validateThemePackage({ schema: 1, id: "a", name: "A", extends: "b" });
    const b = validateThemePackage({ schema: 1, id: "b", name: "B", extends: "a" });
    expect(() => resolveTheme(a, { a, b })).toThrow(/extends cycle/);
  });
});

describe("isResolvedTheme", () => {
  const good = resolveTheme(
    validateThemePackage({ schema: 1, id: "good", name: "Good", tokens: { surface: "#123" } }),
  );

  it("accepts a resolved package", () => {
    expect(isResolvedTheme(good)).toBe(true);
  });

  it("rejects a bad schema, id, or layout role", () => {
    expect(isResolvedTheme({ ...good, schema: 2 })).toBe(false);
    expect(isResolvedTheme({ ...good, id: "Bad Id" })).toBe(false);
    expect(isResolvedTheme({ ...good, id: "a".repeat(65) })).toBe(false);
    expect(isResolvedTheme({ ...good, layout: { ...good.layout, nav: "carousel" } })).toBe(false);
    expect(isResolvedTheme({ ...good, tokens: { logo: "image-set('//x' 1x)" } })).toBe(false);
    expect(isResolvedTheme(null)).toBe(false);
  });
});

describe("built-in contrast", () => {
  const files = readdirSync(path.join(REPO_ROOT, "themes")).filter((file) => file.endsWith(".json") && file !== "contract.json");
  const packages = Object.fromEntries(
    files.map((file) => {
      const pkg = parseThemePackage(readFileSync(path.join(REPO_ROOT, "themes", file), "utf8"));
      return [pkg.id, pkg];
    }),
  );

  it("keeps text and control borders above AA in every built-in", () => {
    const textPairs: Array<[string, string]> = [
      ["foreground", "background"],
      ["on-surface", "surface"],
      ["on-surface", "surface-container"],
      ["on-surface", "surface-container-high"],
      ["on-surface-variant", "surface"],
      ["on-surface-variant", "surface-container"],
    ];
    for (const pkg of Object.values(packages)) {
      const tokens = resolveTheme(pkg, packages).tokens;
      for (const [fg, bg] of textPairs) {
        const foreground = tokens[fg];
        const background = tokens[bg];
        if (!foreground?.startsWith("#") || !background?.startsWith("#")) continue;
        expect(
          contrastRatio(foreground, background),
          `${pkg.id}: ${fg} on ${bg}`,
        ).toBeGreaterThanOrEqual(4.5);
      }
      // Non-text control boundaries need 3:1; alpha and art overlays are out of
      // scope, but the resting input border must stay visible on light packs.
      if (tokens["color-scheme"] === "light") {
        const input = tokens.input;
        const surface = tokens.surface;
        if (input?.startsWith("#") && surface?.startsWith("#")) {
          expect(contrastRatio(input, surface), `${pkg.id}: input border`).toBeGreaterThanOrEqual(3);
        }
      }
    }
  });
});
