/** Resolve a theme package's `extends` chain into a concrete appearance. */

import {
  DEFAULT_CAPABILITIES,
  DEFAULT_LAYOUT,
  ThemeError,
  type ResolvedTheme,
  type ThemePackage,
} from "@/features/theming/lib/schema";

/** Resolve `theme`, following `extends` through `registry`. Throws on an
 *  unknown parent or a cycle instead of silently rendering a partial theme. */
export function resolveTheme(
  theme: ThemePackage,
  registry: Readonly<Record<string, ThemePackage | undefined>> = {},
): ResolvedTheme {
  return resolveInternal(theme, registry, new Set<string>());
}

function resolveInternal(
  theme: ThemePackage,
  registry: Readonly<Record<string, ThemePackage | undefined>>,
  seen: Set<string>,
): ResolvedTheme {
  if (seen.has(theme.id)) {
    throw new ThemeError([`theme ${theme.id} is part of an extends cycle`]);
  }
  seen.add(theme.id);

  let parent: ResolvedTheme | null = null;
  if (theme.extends) {
    const parentPackage = registry[theme.extends];
    if (!parentPackage) {
      throw new ThemeError([`theme ${theme.id} extends unknown theme ${theme.extends}`]);
    }
    parent = resolveInternal(parentPackage, registry, seen);
  }

  return {
    schema: theme.schema,
    id: theme.id,
    name: theme.name,
    description: theme.description ?? parent?.description ?? null,
    tokens: { ...(parent?.tokens ?? {}), ...theme.tokens },
    layout: { ...DEFAULT_LAYOUT, ...(parent?.layout ?? {}), ...(theme.layout ?? {}) },
    capabilities: {
      ...DEFAULT_CAPABILITIES,
      ...(parent?.capabilities ?? {}),
      ...(theme.capabilities ?? {}),
    },
    // Raw CSS is validated and scoped server-side; never inject a preview's
    // unsanitized layer. The server's boot payload carries the sanitized copy.
    css: undefined,
  };
}
