import { strings } from "@/lib/strings";
/** Theme package schema: data-only CSS token values plus a closed layout vocabulary.
 *  The server owns the source of truth (`themes/*.json`); this validates the boot
 *  payload and uploads before they reach the DOM.
 */

import contract from "@/features/theming/lib/theme-contract";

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

/** A raw package: colors may be inherited through `extends`. */
export interface ThemePackage {
  schema: number;
  id: string;
  name: string;
  description?: string;
  extends?: string;
  tokens: Record<string, string>;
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
}

export const DEFAULT_LAYOUT: ThemeLayout = {
  nav: "top",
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
]);
const TOKEN_KEY_PATTERN = /^[a-z][a-z0-9-]*$/;
const ID_PATTERN = /^[a-z0-9][a-z0-9-]*$/;
const MAX_ID_LENGTH = contract.limits.idBytes;
const MAX_TOKEN_KEY_LENGTH = contract.limits.tokenKeyBytes;
const MAX_TOKEN_COUNT = contract.limits.tokenCount;
const MAX_TOKEN_VALUE_LENGTH = contract.limits.tokenValueBytes;
const MAX_MANIFEST_BYTES = contract.limits.manifestBytes;
/** Only these properties may be set by a palette. */
const PALETTE_TOKENS = new Set(contract.paletteTokens);
// Safe CSS token surface: colours, lengths, font stacks, calc()/max()/var(). It
// excludes `:`, `;`, `{`, `}`, `@`, `\`, `<`, `>` and `&`, and only allows an
// ASCII space, so the client accepts exactly what the server does.
const TOKEN_VALUE_PATTERN = /^[A-Za-z0-9#%.,()*+ /'"-]+$/;
const FORBIDDEN_VALUE_PARTS = contract.forbiddenValueParts;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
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
    issues.push(strings.themeValidation.emptyToken(key));
    return;
  }
  if (!TOKEN_VALUE_PATTERN.test(value)) {
    issues.push(strings.themeValidation.characters(key));
    return;
  }
  const lower = value.toLowerCase();
  if (FORBIDDEN_VALUE_PARTS.some((part) => lower.includes(part))) {
    issues.push(strings.themeValidation.reference(key));
  }
}

export function validateThemePackage(raw: unknown): ThemePackage {
  if (!isRecord(raw)) {
    throw new ThemeError([strings.themeValidation.object]);
  }

  const issues: string[] = [];
  for (const key of Object.keys(raw)) {
    if (!TOP_LEVEL_KEYS.has(key)) issues.push(strings.themeValidation.field(key));
  }

  const schema = raw.schema;
  if (typeof schema !== "number" || !Number.isInteger(schema)) {
    issues.push(strings.themeValidation.integer);
  } else if (schema !== THEME_SCHEMA_VERSION) {
    issues.push(strings.themeValidation.version(schema, THEME_SCHEMA_VERSION));
  }

  const id = raw.id;
  if (typeof id !== "string" || !ID_PATTERN.test(id) || id.length > MAX_ID_LENGTH) {
    issues.push(strings.themeValidation.id(MAX_ID_LENGTH));
  }

  const name = raw.name;
  if (typeof name !== "string" || name.trim().length === 0 || name.length > 120) {
    issues.push(strings.themeValidation.name);
  }

  const description = raw.description;
  if (
    description !== undefined &&
    description !== null &&
    (typeof description !== "string" || description.length > 280)
  ) {
    issues.push(strings.themeValidation.description);
  }

  const extendsId = raw.extends;
  if (extendsId !== undefined) {
    if (
      typeof extendsId !== "string" ||
      !ID_PATTERN.test(extendsId) ||
      extendsId.length > MAX_ID_LENGTH
    ) {
      issues.push(strings.themeValidation.extendsId);
    } else if (extendsId === id) {
      issues.push(strings.themeValidation.self);
    }
  }

  const tokens: Record<string, string> = {};
  if (raw.tokens !== undefined) {
    if (!isRecord(raw.tokens)) {
      issues.push(strings.themeValidation.tokens);
    } else if (Object.keys(raw.tokens).length > MAX_TOKEN_COUNT) {
      issues.push(strings.themeValidation.tokenCount(MAX_TOKEN_COUNT));
    } else {
      for (const [key, value] of Object.entries(raw.tokens)) {
        if (!TOKEN_KEY_PATTERN.test(key) || key.length > MAX_TOKEN_KEY_LENGTH) {
          issues.push(strings.themeValidation.invalidName(key));
          continue;
        }
        if (!PALETTE_TOKENS.has(key)) {
          issues.push(strings.themeValidation.palette(key));
          continue;
        }
        if (key === "color-scheme" && value !== "dark" && value !== "light") issues.push(strings.themeValidation.scheme);
        validateTokenValue(key, value, issues);
        if (typeof value === "string") tokens[key] = value;
      }
    }
  }

  if (issues.length > 0) throw new ThemeError(issues);
  if (typeof id !== "string" || typeof name !== "string") {
    throw new ThemeError([strings.themeValidation.identity]);
  }

  return {
    schema: THEME_SCHEMA_VERSION,
    id,
    name,
    ...(typeof description === "string" ? { description } : {}),
    ...(typeof extendsId === "string" ? { extends: extendsId } : {}),
    tokens,
  };
}

export function parseThemePackage(json: string): ThemePackage {
  const bytes = new TextEncoder().encode(json).length;
  if (bytes > MAX_MANIFEST_BYTES) {
    throw new ThemeError([strings.themeValidation.size(MAX_MANIFEST_BYTES)]);
  }
  let raw: unknown;
  try {
    raw = JSON.parse(json);
  } catch (error) {
    throw new ThemeError([
      strings.themeValidation.json(error instanceof Error ? error.message : String(error)),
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
  if (!isRecord(value.tokens) || !isRecord(value.layout) || !isRecord(value.capabilities)) {
    return false;
  }
  const entries = Object.entries(value.tokens);
  if (entries.length > MAX_TOKEN_COUNT) return false;
  for (const [key, token] of entries) {
    if (
      !TOKEN_KEY_PATTERN.test(key) ||
      key.length > MAX_TOKEN_KEY_LENGTH ||
      !PALETTE_TOKENS.has(key) ||
      (key === "color-scheme" && token !== "dark" && token !== "light") ||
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
