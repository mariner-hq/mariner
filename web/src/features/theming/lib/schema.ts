/** Theme package schema.
 *
 * A package is data: CSS token values plus a closed layout vocabulary. The
 * server owns the source of truth (`themes/*.json`); this module validates the
 * boot payload and any future uploaded package before it reaches the DOM.
 */

import contract from "@/features/theming/lib/theme-contract.json";

export const THEME_SCHEMA_VERSION = contract.schema;

export type NavRole = "rail" | "top" | "tiles" | "bottom";
export type NavSetRole = "full" | "simple" | "kid";
export type TargetRole = "standard" | "large";
export type DensityRole = "compact" | "comfortable" | "spacious";
export type ContentRole = "wide" | "boxed";
export type HeroRole = "cinema" | "simple" | "none";
export type CardRole = "poster" | "landscape";
export type MotionRole = "full" | "reduced";
export type ChromeRole = "glass" | "flat";
export type FocusRole = "subtle" | "bold";
export type TypeScaleRole = "standard" | "large";

export const NAV_ROLES: readonly NavRole[] = contract.enums.nav as NavRole[];
export const NAV_SET_ROLES: readonly NavSetRole[] = contract.enums.navSet as NavSetRole[];
export const TARGET_ROLES: readonly TargetRole[] = contract.enums.targets as TargetRole[];
export const DENSITY_ROLES: readonly DensityRole[] = contract.enums.density as DensityRole[];
export const CONTENT_ROLES: readonly ContentRole[] = contract.enums.content as ContentRole[];
export const HERO_ROLES: readonly HeroRole[] = contract.enums.hero as HeroRole[];
export const CARD_ROLES: readonly CardRole[] = contract.enums.cards as CardRole[];
export const MOTION_ROLES: readonly MotionRole[] = contract.enums.motion as MotionRole[];
export const CHROME_ROLES: readonly ChromeRole[] = contract.enums.chrome as ChromeRole[];
export const FOCUS_ROLES: readonly FocusRole[] = contract.enums.focus as FocusRole[];
export const TYPE_SCALE_ROLES: readonly TypeScaleRole[] = contract.enums.typeScale as TypeScaleRole[];

export interface ThemeLayout {
  nav: NavRole;
  navSet: NavSetRole;
  targets: TargetRole;
  density: DensityRole;
  content: ContentRole;
  hero: HeroRole;
  cards: CardRole;
  motion: MotionRole;
  chrome: ChromeRole;
  focus: FocusRole;
  typeScale: TypeScaleRole;
}

export interface ThemeCapabilities {
  showRatingText: boolean;
}

/** A raw package: layout/capabilities may be inherited through `extends`. */
export interface ThemePackage {
  schema: number;
  id: string;
  name: string;
  description?: string;
  extends?: string;
  tokens: Record<string, string>;
  layout?: Partial<ThemeLayout>;
  capabilities?: Partial<ThemeCapabilities>;
  css?: string;
}

/** A package with `extends` resolved and every role concrete. */
export interface ResolvedTheme {
  schema: number;
  id: string;
  name: string;
  description: string | null;
  tokens: Record<string, string>;
  layout: ThemeLayout;
  capabilities: ThemeCapabilities;
  /** Sanitized, scoped admin power-CSS (server-produced only). */
  css?: string;
}

export const DEFAULT_LAYOUT: ThemeLayout = {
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
};

export const DEFAULT_CAPABILITIES: ThemeCapabilities = {
  showRatingText: true,
};

/** Validation/resolution failure with every issue, not just the first. */
export class ThemeError extends Error {
  readonly issues: readonly string[];

  constructor(issues: readonly string[]) {
    super(issues.join("; "));
    this.name = "ThemeError";
    this.issues = issues;
  }
}

const TOP_LEVEL_KEYS = new Set([
  "schema",
  "id",
  "name",
  "description",
  "extends",
  "tokens",
  "layout",
  "capabilities",
  "css",
]);
const LAYOUT_KEYS = new Set(Object.keys(DEFAULT_LAYOUT));
const CAPABILITY_KEYS = new Set(Object.keys(DEFAULT_CAPABILITIES));
const TOKEN_KEY_PATTERN = /^[a-z][a-z0-9-]*$/;
const ID_PATTERN = /^[a-z0-9][a-z0-9-]*$/;
const MAX_ID_LENGTH = contract.limits.idBytes;
const MAX_TOKEN_KEY_LENGTH = contract.limits.tokenKeyBytes;
const MAX_TOKEN_COUNT = contract.limits.tokenCount;
const MAX_TOKEN_VALUE_LENGTH = contract.limits.tokenValueBytes;
const MAX_MANIFEST_BYTES = contract.limits.manifestBytes;
/** Geometry values owned by a layout role, never by a theme token. */
const LAYOUT_OWNED_TOKENS = new Set(contract.layoutOwnedTokens);
// Safe CSS token surface: colours, lengths, font stacks, calc()/max()/var().
// Deliberately excludes `:`, `;`, `{`, `}`, `@`, `\`, `<`, `>` and `&`, and
// only allows an ASCII space so the client accepts exactly what the server does.
const TOKEN_VALUE_PATTERN = /^[A-Za-z0-9#%.,()*+ /'"-]+$/;
const FORBIDDEN_VALUE_PARTS = contract.forbiddenValueParts;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function validateEnum<T extends string>(
  value: unknown,
  allowed: readonly T[],
  field: string,
  issues: string[],
): value is T {
  if (typeof value !== "string" || !(allowed as readonly string[]).includes(value)) {
    issues.push(`${field} must be one of ${allowed.join(", ")}`);
    return false;
  }
  return true;
}

/** A token value safe to forward to `CSSStyleDeclaration.setProperty`. */
export function isSafeTokenValue(value: unknown): value is string {
  if (typeof value !== "string" || value.length === 0 || value.length > MAX_TOKEN_VALUE_LENGTH) {
    return false;
  }
  if (!TOKEN_VALUE_PATTERN.test(value)) return false;
  const lower = value.toLowerCase();
  return !FORBIDDEN_VALUE_PARTS.some((part) => lower.includes(part));
}

function validateTokenValue(key: string, value: unknown, issues: string[]): void {
  if (typeof value !== "string" || value.length === 0 || value.length > MAX_TOKEN_VALUE_LENGTH) {
    issues.push(`token ${key} must be a non-empty string`);
    return;
  }
  if (!TOKEN_VALUE_PATTERN.test(value)) {
    issues.push(`token ${key} contains unsupported characters`);
    return;
  }
  const lower = value.toLowerCase();
  if (FORBIDDEN_VALUE_PARTS.some((part) => lower.includes(part))) {
    issues.push(`token ${key} contains a forbidden reference`);
  }
}

/** Validate an unknown value and return the normalized package. */
export function validateThemePackage(raw: unknown): ThemePackage {
  if (!isRecord(raw)) {
    throw new ThemeError(["theme package must be an object"]);
  }

  const issues: string[] = [];
  for (const key of Object.keys(raw)) {
    if (!TOP_LEVEL_KEYS.has(key)) issues.push(`unknown package field: ${key}`);
  }

  const schema = raw.schema;
  if (typeof schema !== "number" || !Number.isInteger(schema)) {
    issues.push("schema must be an integer");
  } else if (schema !== THEME_SCHEMA_VERSION) {
    issues.push(`unsupported schema ${schema} (expected ${THEME_SCHEMA_VERSION})`);
  }

  const id = raw.id;
  if (typeof id !== "string" || !ID_PATTERN.test(id) || id.length > MAX_ID_LENGTH) {
    issues.push(`id must match ^[a-z0-9][a-z0-9-]*$ and be at most ${MAX_ID_LENGTH} bytes`);
  }

  const name = raw.name;
  if (typeof name !== "string" || name.trim().length === 0 || name.length > 120) {
    issues.push("name must be 1–120 characters");
  }

  const description = raw.description;
  if (
    description !== undefined &&
    description !== null &&
    (typeof description !== "string" || description.length > 280)
  ) {
    issues.push("description must be a string of at most 280 characters");
  }

  const extendsId = raw.extends;
  if (extendsId !== undefined) {
    if (
      typeof extendsId !== "string" ||
      !ID_PATTERN.test(extendsId) ||
      extendsId.length > MAX_ID_LENGTH
    ) {
      issues.push("extends must be a theme id");
    } else if (extendsId === id) {
      issues.push("a theme cannot extend itself");
    }
  }

  const tokens: Record<string, string> = {};
  if (raw.tokens !== undefined) {
    if (!isRecord(raw.tokens)) {
      issues.push("tokens must be an object");
    } else if (Object.keys(raw.tokens).length > MAX_TOKEN_COUNT) {
      issues.push(`a theme may declare at most ${MAX_TOKEN_COUNT} tokens`);
    } else {
      for (const [key, value] of Object.entries(raw.tokens)) {
        if (!TOKEN_KEY_PATTERN.test(key) || key.length > MAX_TOKEN_KEY_LENGTH) {
          issues.push(`invalid token name: ${key}`);
          continue;
        }
        if (LAYOUT_OWNED_TOKENS.has(key) || key.startsWith("shell-")) {
          issues.push(`token ${key} is layout-owned; use the layout role`);
          continue;
        }
        validateTokenValue(key, value, issues);
        if (typeof value === "string") tokens[key] = value;
      }
    }
  }

  const layout: Partial<ThemeLayout> = {};
  if (raw.layout !== undefined) {
    if (!isRecord(raw.layout)) {
      issues.push("layout must be an object");
    } else {
      for (const key of Object.keys(raw.layout)) {
        if (!LAYOUT_KEYS.has(key)) issues.push(`unknown layout role: ${key}`);
      }
      if ("nav" in raw.layout && validateEnum(raw.layout.nav, NAV_ROLES, "layout.nav", issues)) {
        layout.nav = raw.layout.nav;
      }
      if (
        "navSet" in raw.layout &&
        validateEnum(raw.layout.navSet, NAV_SET_ROLES, "layout.navSet", issues)
      ) {
        layout.navSet = raw.layout.navSet;
      }
      if (
        "targets" in raw.layout &&
        validateEnum(raw.layout.targets, TARGET_ROLES, "layout.targets", issues)
      ) {
        layout.targets = raw.layout.targets;
      }
      if (
        "density" in raw.layout &&
        validateEnum(raw.layout.density, DENSITY_ROLES, "layout.density", issues)
      ) {
        layout.density = raw.layout.density;
      }
      if (
        "content" in raw.layout &&
        validateEnum(raw.layout.content, CONTENT_ROLES, "layout.content", issues)
      ) {
        layout.content = raw.layout.content;
      }
      if ("hero" in raw.layout && validateEnum(raw.layout.hero, HERO_ROLES, "layout.hero", issues)) {
        layout.hero = raw.layout.hero;
      }
      if (
        "cards" in raw.layout &&
        validateEnum(raw.layout.cards, CARD_ROLES, "layout.cards", issues)
      ) {
        layout.cards = raw.layout.cards;
      }
      if (
        "motion" in raw.layout &&
        validateEnum(raw.layout.motion, MOTION_ROLES, "layout.motion", issues)
      ) {
        layout.motion = raw.layout.motion;
      }
      if (
        "chrome" in raw.layout &&
        validateEnum(raw.layout.chrome, CHROME_ROLES, "layout.chrome", issues)
      ) {
        layout.chrome = raw.layout.chrome;
      }
      if (
        "focus" in raw.layout &&
        validateEnum(raw.layout.focus, FOCUS_ROLES, "layout.focus", issues)
      ) {
        layout.focus = raw.layout.focus;
      }
      if (
        "typeScale" in raw.layout &&
        validateEnum(raw.layout.typeScale, TYPE_SCALE_ROLES, "layout.typeScale", issues)
      ) {
        layout.typeScale = raw.layout.typeScale;
      }
    }
  }

  const capabilities: Partial<ThemeCapabilities> = {};
  if (raw.capabilities !== undefined) {
    if (!isRecord(raw.capabilities)) {
      issues.push("capabilities must be an object");
    } else {
      for (const key of Object.keys(raw.capabilities)) {
        if (!CAPABILITY_KEYS.has(key)) issues.push(`unknown capability: ${key}`);
      }
      if ("showRatingText" in raw.capabilities) {
        if (typeof raw.capabilities.showRatingText !== "boolean") {
          issues.push("capabilities.showRatingText must be a boolean");
        } else {
          capabilities.showRatingText = raw.capabilities.showRatingText;
        }
      }
    }
  }

  const css = raw.css;
  if (css !== undefined) {
    if (typeof css !== "string") {
      issues.push("css must be a string");
    } else if (new TextEncoder().encode(css).length > contract.limits.cssBytes) {
      issues.push(`css must be at most ${contract.limits.cssBytes} bytes`);
    }
  }

  if (issues.length > 0) throw new ThemeError(issues);
  if (typeof id !== "string" || typeof name !== "string") {
    throw new ThemeError(["id and name must be strings"]);
  }

  return {
    schema: THEME_SCHEMA_VERSION,
    id,
    name,
    ...(typeof description === "string" ? { description } : {}),
    ...(typeof extendsId === "string" ? { extends: extendsId } : {}),
    tokens,
    ...(Object.keys(layout).length > 0 ? { layout } : {}),
    ...(Object.keys(capabilities).length > 0 ? { capabilities } : {}),
    ...(typeof css === "string" ? { css } : {}),
  };
}

/** Parse and validate a theme file. */
export function parseThemePackage(json: string): ThemePackage {
  const bytes = new TextEncoder().encode(json).length;
  if (bytes > MAX_MANIFEST_BYTES) {
    throw new ThemeError([`theme package must be at most ${MAX_MANIFEST_BYTES} bytes`]);
  }
  let raw: unknown;
  try {
    raw = JSON.parse(json);
  } catch (error) {
    throw new ThemeError([
      `theme is not valid JSON: ${error instanceof Error ? error.message : String(error)}`,
    ]);
  }
  return validateThemePackage(raw);
}

/** Runtime guard for the boot payload (same-origin, but typed as unknown). */
export function isResolvedTheme(value: unknown): value is ResolvedTheme {
  if (!isRecord(value)) return false;
  if (value.schema !== THEME_SCHEMA_VERSION) return false;
  if (typeof value.id !== "string" || !ID_PATTERN.test(value.id)) return false;
  if (value.id.length > MAX_ID_LENGTH) return false;
  if (typeof value.name !== "string" || value.name.length > 120) return false;
  if (value.description !== null && (typeof value.description !== "string" || value.description.length > 280)) {
    return false;
  }
  if (
    value.css !== undefined &&
    (typeof value.css !== "string" || new TextEncoder().encode(value.css).length > contract.limits.cssBytes)
  ) {
    return false;
  }
  if (!isRecord(value.tokens) || !isRecord(value.layout) || !isRecord(value.capabilities)) {
    return false;
  }
  const entries = Object.entries(value.tokens);
  if (entries.length > MAX_TOKEN_COUNT) return false;
  for (const [key, token] of entries) {
    if (
      !TOKEN_KEY_PATTERN.test(key) ||
      key.length > MAX_TOKEN_KEY_LENGTH ||
      !isSafeTokenValue(token)
    ) {
      return false;
    }
  }
  if (typeof value.capabilities.showRatingText !== "boolean") return false;
  return (
    (NAV_ROLES as readonly unknown[]).includes(value.layout.nav) &&
    (NAV_SET_ROLES as readonly unknown[]).includes(value.layout.navSet) &&
    (TARGET_ROLES as readonly unknown[]).includes(value.layout.targets) &&
    (DENSITY_ROLES as readonly unknown[]).includes(value.layout.density) &&
    (CONTENT_ROLES as readonly unknown[]).includes(value.layout.content) &&
    (HERO_ROLES as readonly unknown[]).includes(value.layout.hero) &&
    (CARD_ROLES as readonly unknown[]).includes(value.layout.cards) &&
    (MOTION_ROLES as readonly unknown[]).includes(value.layout.motion) &&
    (CHROME_ROLES as readonly unknown[]).includes(value.layout.chrome) &&
    (FOCUS_ROLES as readonly unknown[]).includes(value.layout.focus) &&
    (TYPE_SCALE_ROLES as readonly unknown[]).includes(value.layout.typeScale)
  );
}
