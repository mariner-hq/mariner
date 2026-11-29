/** Apply a resolved theme to the document root.
 *
 * Only CSS custom properties are written (the sanctioned design-system
 * carve-out), never inline layout properties. Components read the tokens
 * through the existing Tailwind utilities; the layout roles are `data-*`
 * attributes.
 */

import type { ResolvedTheme } from "@/features/theming/lib/schema";

const TOKEN_PREFIX = "--theme-";

export function applyTheme(
  theme: ResolvedTheme,
  root: HTMLElement = document.documentElement,
): void {
  root.dataset.theme = theme.id;
  root.dataset.colorScheme = theme.tokens["color-scheme"] ?? "dark";
  // Keep native controls (scrollbars, selects, date pickers) in the resolved
  // scheme during an admin preview; the boot script sets the same property.
  root.style.colorScheme = theme.tokens["color-scheme"] ?? "dark";
  root.dataset.nav = theme.layout.nav;
  root.dataset.navSet = theme.layout.navSet;
  root.dataset.targets = theme.layout.targets;
  root.dataset.density = theme.layout.density;
  root.dataset.content = theme.layout.content;
  root.dataset.hero = theme.layout.hero;
  root.dataset.cards = theme.layout.cards;
  root.dataset.motion = theme.layout.motion;
  root.dataset.chrome = theme.layout.chrome;
  root.dataset.focus = theme.layout.focus;
  root.dataset.typeScale = theme.layout.typeScale;

  // Drop tokens from the previous package so a leaner theme cannot inherit a
  // stale value. Component-owned variables (--fill, --preview-*, …) are left
  // alone.
  const stale: string[] = [];
  for (let index = 0; index < root.style.length; index += 1) {
    const property = root.style.item(index);
    if (property.startsWith(TOKEN_PREFIX)) stale.push(property);
  }
  for (const property of stale) root.style.removeProperty(property);

  for (const [name, value] of Object.entries(theme.tokens)) {
    root.style.setProperty(`${TOKEN_PREFIX}${name}`, value);
  }

  const doc = root.ownerDocument;
  let style = doc.getElementById("theme-power-css") as HTMLStyleElement | null;
  if (theme.css) {
    if (!style) {
      style = doc.createElement("style");
      style.id = "theme-power-css";
      doc.head.appendChild(style);
    }
    style.textContent = theme.css;
  } else if (style) {
    style.remove();
  }
}
