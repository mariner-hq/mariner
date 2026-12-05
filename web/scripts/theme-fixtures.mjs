#!/usr/bin/env node
/** Render one screenshot per built-in theme.
 *
 * This is a lightweight visual-regression fixture, not a browser test: it
 * builds the real stylesheet, applies each resolved package to a representative
 * shell, and captures 1440x1000 screenshots with headless Chrome. Run from
 * `web/` after `pnpm build`:
 *
 *   node scripts/theme-fixtures.mjs
 *
 * Output: `docs/public/themes/<id>.png` in the sibling `mariner-docs`
 * repository. Set `THEME_FIXTURE_OUT` to override the directory.
 */

import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import path from "node:path";

const webRoot = process.cwd();
const repoRoot = path.resolve(webRoot, "..");
const themesDir = path.join(repoRoot, "themes");
const outDir = process.env.THEME_FIXTURE_OUT
  ? path.resolve(process.env.THEME_FIXTURE_OUT)
  : path.resolve(repoRoot, "..", "mariner-docs", "docs", "public", "themes");
const chrome = process.env.CHROME_BIN ?? "google-chrome";

function loadThemes() {
  const packages = {};
  for (const file of readdirSync(themesDir).filter(
    (name) => name.endsWith(".json") && name !== "contract.json",
  )) {
    const pkg = JSON.parse(readFileSync(path.join(themesDir, file), "utf8"));
    packages[pkg.id] = pkg;
  }
  return packages;
}

function resolveTheme(pkg, packages, seen = new Set()) {
  if (seen.has(pkg.id)) throw new Error(`extends cycle at ${pkg.id}`);
  seen.add(pkg.id);
  const parent = pkg.extends ? resolveTheme(packages[pkg.extends], packages, seen) : null;
  return {
    id: pkg.id,
    name: pkg.name,
    tokens: { ...(parent?.tokens ?? {}), ...(pkg.tokens ?? {}) },
    layout: {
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
      ...(parent?.layout ?? {}),
      ...(pkg.layout ?? {}),
    },
    capabilities: {
      showRatingText: true,
      ...(parent?.capabilities ?? {}),
      ...(pkg.capabilities ?? {}),
    },
    css: pkg.css ?? parent?.css,
  };
}

function cssAsset() {
  const assets = path.join(webRoot, "dist", "assets");
  const css = readdirSync(assets).find((file) => file.endsWith(".css"));
  if (!css) throw new Error("no built CSS in web/dist/assets; run `pnpm build` first");
  return path.join(assets, css);
}

function html(theme) {
  const tokens = JSON.stringify(theme.tokens).replace(/</g, "\\u003c");
  const layout = JSON.stringify(theme.layout);
  const css = JSON.stringify(theme.css ?? "");
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<link rel="stylesheet" href="file://${cssAsset()}" />
<style>html,body{margin:0}body{height:100vh}code{font-size:11px}</style>
</head>
<body class="bg-background text-foreground antialiased">
<div class="p-6 space-y-5">
  <header class="chrome-scrim chrome-border flex items-center gap-3 rounded-xl border p-4 backdrop-blur-xl">
    <div class="flex h-9 w-9 items-center justify-center rounded-full bg-accent-sea-glass text-on-primary font-bold">M</div>
    <span class="text-headline-md font-headline-md font-bold text-accent-sea-glass">Mariner</span>
    <div class="topbar-search ml-auto hidden w-full sm:block"><div class="h-9 rounded-full border border-input chrome-surface px-3 text-sm leading-9 text-on-surface-variant">Search</div></div>
    <div class="h-9 w-9 rounded-full bg-surface-container-high"></div>
  </header>
  <nav class="chrome-scrim chrome-border flex gap-2 rounded-xl border p-2 text-sm backdrop-blur-xl">
    <a class="rounded-lg bg-accent-sea-glass px-3 py-2 text-on-primary">Home</a>
    <a class="rounded-lg px-3 py-2 text-on-surface-variant">Libraries</a>
    <a class="rounded-lg px-3 py-2 text-on-surface-variant">Genres</a>
    <a class="rounded-lg px-3 py-2 text-on-surface-variant">Collections</a>
    <a class="rounded-lg px-3 py-2 text-on-surface-variant">Favorites</a>
  </nav>
  <section class="hero-stage relative overflow-hidden rounded-2xl border border-outline-variant bg-surface-container p-8">
    <div class="absolute inset-0 bg-gradient-to-r from-overlay-scrim to-transparent"></div>
    <div class="relative max-w-2xl space-y-3">
      <p class="text-label-md uppercase tracking-wider text-on-media">Featured</p>
      <h1 class="text-headline-lg font-headline-lg text-on-media">The Lighthouse</h1>
      <p class="max-w-prose text-body-md text-on-media/70">A keeper and a young man descend into madness on a remote New England island.</p>
      <div class="flex gap-3 pt-2">
        <button class="rounded-full bg-accent-sea-glass px-5 py-2 font-medium text-on-primary">Play</button>
        <button class="hero-action rounded-full border px-5 py-2 text-on-media">More info</button>
      </div>
    </div>
  </section>
  <section class="grid grid-cols-4 gap-4">
    ${["Dune", "Arrival", "Blade Runner", "The Thing"]
      .map(
        (title) => `<div class="space-y-2">
      <div class="aspect-[2/3] rounded-xl bg-gradient-to-br from-surface-container-high to-surface-container"></div>
      <p class="text-sm font-medium text-on-surface">${title}</p>
      <p class="text-xs text-on-surface-variant">2021 · 4K</p>
    </div>`,
      )
      .join("")}
  </section>
  <section class="grid grid-cols-2 gap-4">
    <div class="rounded-xl border border-outline-variant bg-surface-container p-4 space-y-3">
      <p class="text-sm font-medium text-on-surface">Appearance</p>
      <label class="block text-xs text-on-surface-variant">Theme</label>
      <div class="h-9 rounded-lg border border-input bg-surface-container-high px-3 text-sm leading-9 text-on-surface">${theme.name}</div>
      <button class="rounded-md bg-accent-sea-glass px-3 py-2 text-xs text-on-primary">Apply theme</button>
    </div>
    <div class="rounded-xl border border-outline-variant bg-surface-container p-4 space-y-3">
      <p class="text-sm font-medium text-on-surface">Player</p>
      <div class="rounded-lg bg-overlay-scrim p-3 text-on-media">
        <div class="h-24 rounded bg-gradient-to-br from-surface-container-high to-surface-container"></div>
        <div class="mt-2 flex items-center gap-3 text-sm"><span>▶</span><span>12:34 / 1:58:00</span><span class="ml-auto">⚙ ⛶</span></div>
      </div>
    </div>
  </section>
  <p class="text-xs text-on-surface-variant">Body text · secondary text · <span class="text-error">error</span> · <span class="text-accent-sea-glass">accent</span></p>
</div>
<script>
  const tokens = ${tokens};
  const layout = ${layout};
  const css = ${css};
  const root = document.documentElement;
  root.dataset.theme = ${JSON.stringify(theme.id)};
  root.dataset.colorScheme = tokens["color-scheme"] ?? "dark";
  root.style.colorScheme = tokens["color-scheme"] ?? "dark";
  for (const [key, value] of Object.entries(layout)) root.dataset[key] = value;
  for (const [key, value] of Object.entries(tokens)) root.style.setProperty("--theme-" + key, value);
  if (css) {
    const style = document.createElement("style");
    style.id = "theme-power-css";
    style.textContent = css;
    document.head.appendChild(style);
  }
</script>
</body>
</html>`;
}

const packages = loadThemes();
mkdirSync(outDir, { recursive: true });
const tmp = path.join("/tmp/opencode", "theme-fixtures");
mkdirSync(tmp, { recursive: true });
for (const pkg of Object.values(packages)) {
  const theme = resolveTheme(pkg, packages);
  const htmlPath = path.join(tmp, `${pkg.id}.html`);
  writeFileSync(htmlPath, html(theme));
  const out = path.join(outDir, `${pkg.id}.png`);
  execFileSync(
    chrome,
    [
      "--headless=new",
      "--disable-gpu",
      "--no-sandbox",
      "--hide-scrollbars",
      "--force-device-scale-factor=1",
      "--window-size=1440,1600",
      `--screenshot=${out}`,
      `file://${htmlPath}`,
    ],
    { stdio: "inherit" },
  );
  console.log(`wrote ${out}`);
}
