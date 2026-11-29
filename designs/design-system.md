---
name: Mariner
colors:
  surface: '#131314'
  surface-dim: '#131314'
  surface-bright: '#39393a'
  surface-container-lowest: '#0e0e0f'
  surface-container-low: '#1b1b1d'
  surface-container: '#201f21'
  surface-container-high: '#2a2a2b'
  surface-container-highest: '#353436'
  on-surface: '#e5e2e3'
  on-surface-variant: '#c6c6cc'
  inverse-surface: '#e5e2e3'
  inverse-on-surface: '#303031'
  outline: '#909096'
  outline-variant: '#45474c'
  surface-tint: '#c0c6da'
  primary: '#c0c6da'
  on-primary: '#2a3040'
  primary-container: '#0b1220'
  on-primary-container: '#777d8f'
  inverse-primary: '#585e6f'
  secondary: '#bec6dd'
  on-secondary: '#283042'
  secondary-container: '#3e475a'
  on-secondary-container: '#acb5cc'
  tertiary: '#bcc7de'
  on-tertiary: '#263143'
  tertiary-container: '#071223'
  on-tertiary-container: '#737e93'
  error: '#ffb4ab'
  on-error: '#690005'
  error-container: '#93000a'
  on-error-container: '#ffdad6'
  primary-fixed: '#dce2f6'
  primary-fixed-dim: '#c0c6da'
  on-primary-fixed: '#151b2a'
  on-primary-fixed-variant: '#404757'
  secondary-fixed: '#dae2fa'
  secondary-fixed-dim: '#bec6dd'
  on-secondary-fixed: '#131c2d'
  on-secondary-fixed-variant: '#3e475a'
  tertiary-fixed: '#d8e3fb'
  tertiary-fixed-dim: '#bcc7de'
  on-tertiary-fixed: '#111c2d'
  on-tertiary-fixed-variant: '#3c475a'
  background: '#131314'
  on-background: '#e5e2e3'
  surface-variant: '#353436'
  accent-sea-glass: '#14B8A6'
  text-foam: '#F8FAFC'
  text-muted: '#94A3B8'
  overlay-scrim: rgba(0, 0, 0, 0.7)
typography:
  display-hero:
    fontFamily: Inter
    fontSize: 40px
    fontWeight: '700'
    lineHeight: 48px
    letterSpacing: -0.02em
  headline-lg:
    fontFamily: Inter
    fontSize: 32px
    fontWeight: '600'
    lineHeight: 40px
  headline-md:
    fontFamily: Inter
    fontSize: 24px
    fontWeight: '600'
    lineHeight: 32px
  body-lg:
    fontFamily: Inter
    fontSize: 16px
    fontWeight: '400'
    lineHeight: 24px
  body-md:
    fontFamily: Inter
    fontSize: 14px
    fontWeight: '400'
    lineHeight: 20px
  label-md:
    fontFamily: Inter
    fontSize: 12px
    fontWeight: '500'
    lineHeight: 16px
    letterSpacing: 0.05em
  numeral-data:
    fontFamily: Inter
    fontSize: 14px
    fontWeight: '400'
    lineHeight: 20px
rounded:
  sm: 0.25rem
  DEFAULT: 0.5rem
  md: 0.75rem
  lg: 1rem
  xl: 1.5rem
  full: 9999px
spacing:
  unit: 8px
  micro: 4px
  gutter-desktop: 24px
  gutter-mobile: 16px
  margin-main: 32px
  max-width: 1440px
---

# Mariner — Design Language & UI Spec (v1)

> **Status: v1 — canonical.** This file merges the draft `design.md`, its token
> codification (`DESIGN.md`), and the Stitch guideline
> (`mariner_design_system_guideline_design.md`) into one source of truth for the
> `web/` implementation. The frontmatter tokens are grounded in the **114 shipped
> screen exports** (`designs/screens/*/code.html`) — the palette was verified
> identical across every file, and sea-glass is the single accent used by all of
> them. When a sketch prompt, the guideline, or an old doc disagrees with this
> file, **this file wins** — fix the other doc, not the design.
>
> Companions: `designs/README.md` (screen inventory) ·
> `designs/sketches/00-design-context.md` (compact shared context) ·
> `designs/screens/` (114 code.html exports — the visual ground truth).

---

## 1. Design principles

1. **The art is the interface.** Posters, stills, and album art carry the
   emotional load. UI chrome recedes — dark, quiet, thin — and never
   competes with the imagery.
2. **Calm by default.** Nothing flashes, pulses, or begs. Notifications
   are banners, not sirens; errors are plain sentences with one next
   step. The product feels like a well-kept living room, not a cockpit.
3. **Familiar on purpose.** Layouts follow the media-server grammar
   (Jellyfin/Plex) so migration is effortless — horizontal rows, hero
   detail pages, a left rail. Familiarity is a feature; the *craft* is
   where Mariner differs.
4. **Honest and plain.** Every message names what happened, why it
   matters, and what to do next. No error codes for people, no "premium"
   anywhere, no dark patterns. The UI never claims something it can't
   back with a real endpoint.
5. **One product, four rooms.** Admin, standard user, kid, guest — same
   design language, radically different surfaces (see §12).
6. **Accessibility is a mode, not a patch.** Contrast, focus, and text
   scaling are baked into the tokens; "easy reading" mode (§13) is a
   first-class variant, not a CSS afterthought.

---

## 2. Brand & personality

- **Identity:** *"Your media. Your server. Your rules, forever."* A
  self-hosted, community-funded media server built on privacy, autonomy,
  and cinematic excellence. Named for the sea — the brand carries a
  quiet maritime soul: calm, deep, resilient.
- **Creative direction:** cinematic & dark-first (deep, atmospheric
  backgrounds so artwork stays the emotional anchor); recessive chrome
  (hairline strokes and subtle tonal shifts, not high-contrast blocks);
  verbatim & honest communication ("This page drifted offshore" for a
  404 — never technical-deadpan, never corporate).
- **Mark:** a simple **wave / compass line mark** — used small in the
  top bar, large on auth and guest pages, and as the placeholder motif
  for missing media artwork (drawn once, reused everywhere).

---

## 3. Color — decided

**Dark is the default package; light, persona, and fun packages override the
same tokens.** The token values below are the `mariner-dark` baseline (and are
reproduced verbatim in `web/src/index.css` as Tailwind v4 `@theme` tokens).
The system is a navy-neutral M3 scale with **one** accent per package:

| Token | Value | Role |
|---|---|---|
| `bg/base` (`primary-container`) | `#0B1220` | maritime navy — auth backdrop, empty states, guest pages |
| `bg/surface` | `#131314` | app canvas (`html` background; `body` stays transparent so the ambient poster wash can float above it) |
| `bg/surface-container` | `#201F21` | cards, inputs / recessed controls, menus |
| `bg/surface-container-high` | `#2A2A2B` | shell chrome (top bar, rail), raised controls |
| `accent` (`accent-sea-glass`) | `#14B8A6` | **the one accent** — primary actions, focus, active states, progress |
| `text/primary` (foam) | `#F8FAFC` | headlines, body |
| `text/secondary` (muted) | `#94A3B8` | metadata, captions |
| `destructive` (`error`) | `#FFB4AB` | errors, delete actions, revoked states (M3 error scale) |
| `warning` | `#FBBF24` | non-error attention — presence-away party seats, degraded states |
| `overlay` | `black @ 70%` | hero gradients, modals, player chrome |

Rules:
- Accent is used sparingly — one accent per screen, never rainbow.
- Content-rating chips, role badges, and status pills use the semantic
  set but stay muted (tinted surfaces, not neon).
- All text-on-background pairs target **WCAG AA** (4.5:1) at rest. On the
  default dark accent `on-primary` is dark (`#2A3040`); light packages darken
  `accent-sea-glass` (`#115e59`) and set `on-primary` to white. The
  `theme-package` AA test checks every built-in pair, so an accent/on-primary
  change cannot land without passing.

---

## 4. Typography — decided

- **UI face:** **Inter** (SIL OFL — license-safe under ADR-029's no-GPL
  rule). System-font fallback stack for the shipped binary (no font
  bundling in v1); `web/` may load Inter at runtime.
- **Display:** the same family, heavier weights, generous tracking — no
  second display face in v1.
- **Scale:** compact but legible — 14px base UI, 24–40px page titles,
  oversized type reserved for auth/empty states and easy-reading mode.
  Named steps (from frontmatter): `display-hero` 40/48/700/−0.02em,
  `headline-lg` 32/40/600, `headline-md` 24/32/600, `body-lg` 16/24,
  `body-md` 14/20, `label-md` 12/16/500/+0.05em (uppercase for
  metadata), `numeral-data` 14/20 (tabular figures).
- **Numerals:** tabular figures for times, durations, sizes, counters
  so numbers don't jitter.
- **Line length:** body text capped (~60–70ch); overviews stay
  readable, never full-width rivers.

---

## 5. Spacing & layout system

- **8pt grid** everywhere; 4pt only for icon/label micro-spacing.
- **Card grid:** portrait poster 2:3, episode 16:9, album 1:1 — with
  consistent gutters (16px mobile / 24px desktop).
- **Rows on home:** horizontal scroll strips with edge fades **in the
  gutters** (the track's inline padding equals the fade width, so no full
  card ever rests under a fade) and **paging arrows** that appear only
  while the strip can actually scroll in that direction; row headers
  20px, 2–3 rows visible above the fold.
- **Page width** fills the shell column up to a comfortable cap that
  ramps to **75% of the column on ultra-wide screens** (`max(1440px,
  75%)`, still centered) — the fixed 1440px cap read ~66% of the column
  on 2560-wide displays; content never hugs the bezels (TV-sized screens
  get a larger row height, not more columns).
- **Hit targets ≥ 44px** on touch; rail collapses to icons ≤ 1024px.

---

## 6. Surfaces & elevation

- **Layers:** canvas → rail/topbar (`surface-container-high`, hairline
  border) → cards (`surface-container`, soft shadow) → modals/popovers
  (elevated + backdrop blur/dim).
- **Cards:** rounded ~8–12px, subtle border + soft shadow; hover lifts
  ~2px and reveals quick actions (play, favorite, menu).
- **Player overlays:** always translucent with a gradient scrim —
  controls never sit on raw video.
- **Poster treatment:** artwork fills the card edge-to-edge (no white
  frames); missing art = wave motif on deep gradient (§7).

---

## 7. Iconography & imagery

- **Icons:** `lucide-react` (the stack pins it) — consistent 1.5–2px
  stroke, rounded caps; filled state only for active/favorited. The
  screen exports used Material Symbols; ports map symbols to lucide
  equivalents (e.g. `sailing` → `Sailboat`, `oil_barrel` → `Film`).
- **Wave motif:** the recurring brand glyph — auth backdrop, empty
  states, placeholders, guest pages. Drawn once (`WavePattern`), reused
  everywhere.
- **Empty states:** illustrated (soft, flat, dark-palette) with one
  action. Never a bare message.
- **Avatars:** photos/art-first; initials only as a fallback inside the
  same circular frame.

---

## 8. Motion & micro-interactions

- **Skeletons, not spinners**, in grids (poster-shaped shimmer).
- Hover reveals are fast (120–150ms ease-out); page/row transitions
  calm (200–250ms); nothing springs.
- **Ambient poster wash:** hovering a poster card projects a blurred,
  ~15%-opacity copy of the art onto the top of the background (300ms
  opacity crossfade) — the backdrop echoes the artwork's colors instead
  of competing with it. Decorative only (`aria-hidden`), non-interactive,
  never on touch-first flows.
- Player controls **auto-hide** (~2.5s idle) and crossfade — never
  snap.
- Progress updates (downloads, scans, party sync) animate gently; live
  feed entries slide in with a quiet "N new" pill.
- **`prefers-reduced-motion`** disables all of the above.
- **Cinema hero auto-advance:** the home carousel moves every 10s and
  wraps endlessly. It pauses while the pointer hovers the carousel or
  keyboard focus is inside it, and never auto-moves for
  `prefers-reduced-motion` users (JS-driven, so not covered by the CSS
  media query).

### Sanctioned CSS utilities (`web/src/index.css`)

Motion and dynamic-layout values that no static Tailwind utility can express
are defined **once** in `web/src/index.css` as named rules/`@utility`s — never
inlined as arbitrary values (`transition-[…]`, `w-[…]`) or style-object layout
properties in components. Adding or changing one updates this file **and**
`index.css` in the same change (ADR-050):

| Utility | Purpose |
|---|---|
| `transition-fade-hide` | Overlay fade-then-hide: visibility flips discretely after the opacity fade so hidden controls never trap focus (poster-card hover actions) |
| `transition-height` / `transition-width` / `transition-right` / `transition-left` / `transition-padding` | One-off property transitions — seek-track hover grow, progress fill, the player stage right-edge "push" when the settings drawer opens, and the desktop rail dock (header `left` + content `padding` follow the rail width so the collapse stays in sync) |
| `.w-fill` / `.l-fill` | Runtime-percentage widths/lefts driven by a `--fill` custom property — components set only the CSS var (via `cssVars` in `lib/utils.ts`), never `width:`/`left:` inline (progress, seek-bar fills/thumb/tooltip) |
| `.l-fill-left` / `.w-fill-width` | Windowed fills with an explicit left edge AND width (seek bar's buffered region: `[session start, buffered edge]` in content time) |
| `.trickplay-preview` | Seek-bar thumbnail preview — sprite geometry (dimensions, offsets) is dynamic per manifest, so the component sets `--preview-width/height`, `--sprite-url/size/position` custom properties and this rule maps them onto the background properties |
| `subtitle-anchor-high` / `subtitle-anchor-low` | Subtitle overlay anchor heights (30% / 15% from the bottom) — the settings → subtitles → position picker |
| `z-overlay` | Subtitle overlay z-layer (5) — above the video, below the chrome controls |
| `max-w-subtitle` | Subtitle cue box width cap (80%) — keeps long lines off the screen edges |
| `w-mini-player` / `max-w-mini-player` | Mini-player card sizing (22rem wide, capped at 92vw) — the PiP card floats over the app |
| `volume-slider` | Vertical volume slider (player controls popup) — `writing-mode: vertical-lr` + `direction: rtl` turns the range axis vertical with min at the bottom (dragging up = louder) |
| `.chrome-border` / `.chrome-surface` / `.chrome-hover` / `.chrome-hover-border` | Shell chrome alpha — reads `--theme-chrome-*`, so a light theme swaps white-on-dark alpha for dark-on-light alpha without component forks |
| `.shell-topbar` / `.shell-rail` / `.shell-nav-strip` / `.shell-main` | Shell geometry roles. `--theme-shell-topbar-height`, `--shell-nav-width`, `--theme-shell-main-top*` and `--theme-shell-bottom-nav-height` are the single source for the top bar, rail, navigation strip, and content padding; `data-nav` picks the placement |
| `--theme-hero-button-*` | Hero secondary-action chrome (background/border + hover) so a package can swap the on-media button without literal `white`/`black` alpha. Light/persona packs inherit the dark-media defaults because their hero scrim is dark. |
| `h-form-control` | Create-collection button height (42px) matching the input's natural height (`py-2.5` + `text-sm` line-height + border) so the row reads as one control |
| `max-h-dialog` | Dialog scroll-region cap (roadmap list, tall pickers) — 60vh |
| `activity-bar-height` | Profile activity-chart bar height — the component sets only `--activity-bar-height` (via `cssVars`), never `height:` inline |
| `min-h-viewport-remaining` | Full-surface loading state — viewport height minus page chrome (`calc(100vh - 12rem)`) so the centered spinner sits inside the content area |
| `min-h-party` | Party page's content-centered column — keeps the hero above the fold (70vh) |
| `.progress-indeterminate` | Indeterminate progress sweep (scan file-walk — no denominator yet); the global `prefers-reduced-motion` rule collapses the animation |
| `.party-breathe` | Party nav-indicator pulse while any party is active — color-only breathing between `--color-on-surface-variant` and `--color-accent-sea-glass` (2.4s, via the tokens — not literals); the global `prefers-reduced-motion` rule collapses the animation |
| `.party-reaction-float` | Party reaction burst over the picture — an emoji floats up and fades (2.8s, via the tokens where used); the fly garnish of a reaction whose chat line is the record. The layer opts out under `prefers-reduced-motion` in JS; the global CSS rule collapses it as a backstop |

---

## 9. Component inventory — the shared kit

The shared kit (`web/src/components/ui/` + `web/src/components/`) every
screen is built from. Anatomy notes here; exact visuals in the screens.

| Component | Notes |
|---|---|
| Button | primary (M3 periwinkle), **accent (sea-glass)**, secondary (outline), ghost, **inverse** (light pill for CTAs sitting on artwork), destructive; full-width on mobile |
| Card / poster card | 5 variants (poster / episode / album / person / placeholder), shared hover overlay (play + favorite + menu) |
| Seek bar / progress bar | one component — trickplay thumbstrip, buffered segment, time counters; tabular figures |
| Chip / badge | genre chips, role badges, rating limits, status pills (active/expired/revoked) |
| Avatar | circular, photo-first, initials fallback |
| Modal / dialog | centered, elevated + dim, one primary action; used for PIN, share, rematch, forms |
| Menu / dropdown | dark, rounded; item overflow menu is the single per-item action home |
| Toast / banner | top-right toasts (downloads), top bar banners (offline, warnings) |
| Empty state | illustration (wave motif) + headline + one action |
| Skeleton | poster-shaped shimmer for all grids |
| Input / field | dark surface, visible sea-glass focus ring; labels above, errors inline |
| Textarea | multi-line sibling of Input (overview fields); same surface, ring, and disabled treatment |
| Toggle / radio / checkbox | used for grants, autoplay, schedules, permissions |
| Slider | range input for percentage preferences (default volume) and any continuous value; sea-glass accent, `label` required |
| Tabs | seasons, quality, settings sections |
| Table | admin lists (users, webhooks, tokens, health) — cards on mobile |
| PIN entry | large centered dots, error + lockout states |
| Player control set | play/pause, seek, volume, settings, subs, PiP, fullscreen, cast |

---

## 10. States — the full matrix

Every interactive surface renders: **default → hover → focus →
active/selected → disabled** — plus the five content states:

| State | Pattern |
|---|---|
| Loading | poster skeletons; player = subtle spinner over dimmed frame |
| Empty | illustrated, one action, never "no items found" |
| Error | plain sentence + one next step; banner or inline, never a code |
| Offline | persistent slim banner, cached content stays readable |
| Restricted (kid/parental) | content absent (server-side) — UI never shows ghosts of locked items |

---

## 11. Layouts

1. **Shell** — translucent glass top bar with a centered, wide glass search pill, activity bell, and account capsule (name + chevron) at the right; beside it a **full-height left rail** (starts at the viewport top, never below the top bar) that collapses to an icon dock on desktop via the top bar's panel toggle; admin sits at the rail's foot; bottom nav on mobile.
2. **Home** — cinema hero carousel (one spotlight slide from the newest
   content, backdrop scrims, chevron + pill-dot navigation, 10s
   auto-advance that pauses on hover/focus, and a quick-favorite heart on
   each slide). Slide art **stretches to fill the panel at any aspect
   ratio** (`object-fill` — the same treatment the detail-page hero gives
   its backdrop wash): the whole image shows edge-to-edge whether it is a
   proper 16:9 backdrop, a wider 2.39:1 still, or a poster, and it is
   never cover-cropped into a random zoom → wide 16:9 continue-watching
   row (single play affordance) → portrait recent-additions row per
   library → favorites rail when the user has favorites. Curated rails
   only surface entries with real metadata + art.
3. **Library/browse** — header + toolbar + responsive poster grid.
4. **Detail** — hero backdrop + poster + meta + action bar + cast/rows.
5. **Player** — full-bleed video, minimal chrome, overlays on demand.
6. **Admin** — dense-but-calm tables/cards; forms as modals or
   two-column pages.
7. **Guest** — app-stripped-to-essentials: one scope, one action.
8. **Auth / first-run** — centered single-card screens over the
   maritime backdrop.

Breakpoints: desktop ≥ 1280 · tablet 768–1280 (rail collapses, grids
shrink) · mobile < 768 (bottom nav, stacked cards, sheet menus).

---

## 12. Theming and personas

Appearance is a **declarative theme package** (ADR-089): one manifest declares
tokens (colour, type, density, radius, motion) and layout roles (navigation
placement and destination set, content width, hero/card shape, focus treatment). Personas are
built-in packages, not a second rendering system; a new theme or persona is
data, not a fork. Built-ins live in `themes/` (`mariner-dark`, `mariner-light`,
`kid`, `grandparent`, `high-contrast`, `turtle`, `midnight-cinema`,
`vaporwave`, `forest`, `paper`); the boot payload resolves the user's
`profiles.theme_id` first, then `profile.kind` to a persona pack, then the
server-wide active theme. The previous persona-only registry (ADR-078) is
superseded and removed.

- **Admin:** everything — users, shares, webhooks, settings, health.
- **Standard user:** the full rail, browse/search/play/collections; no admin
  surfaces exist in the rail, not even greyed out.
- **Kid:** bottom nav over a short destination set, large tap targets, a simple
  static hero, rating text omitted; the server-side PIN gate lifts the content
  ceiling for one session.
- **Guest:** no rail, no profile, no search — the token's scope and nothing
  else; distinct expired/revoked states.
- **Grandparent:** simple rail, large type and targets, no hero carousel, boxed
  content, bold focus, flat chrome, reduced motion.

The active package is exposed as `data-theme` plus layout attributes on
`<html>`; token/scale overrides are pure CSS and stay out of components.
Every user can choose any catalog package from their profile; admins own the
catalog and the system default.


---

## 13. Accessibility

- WCAG AA contrast on all text; focus rings visible (sea-glass, ~3px)
  in both themes.
- Full keyboard + arrow-key navigation; player has a shortcut set.
- `prefers-reduced-motion` respected globally.
- Text scales to 200% without breakage; easy-reading mode is a
  supported variant of the shell.
- Interface language is a per-profile setting (i18n-ready strings
  module; MAR-088) — layouts survive +40% text length (German/French).

---

## 14. Resolved & open questions

**Resolved (decided by the shipped screens, verified across all 114):**
1. Accent: **sea-glass green `#14B8A6`** (amber was an alternative in
   the draft; no shipped screen uses it).
2. Typography: **single-family Inter**, no display serif.
3. Mark: **wave / compass line mark** (used for auth, placeholders).
4. Dark theme only in v1 — confirmed deferral of light theme.

**Still open (post-v1 or needs design work):**
- Poster placeholder: wave motif on gradient — exact direction/tile
  texture.
- Player overlay density on TV-sized screens vs. desktop.

---

## 15. How this maps to the repo

- `designs/README.md` — the inventory: which screens exist, backend
  status, do-first order.
- `designs/design-system.md` — this file: the canonical language and
  tokens.
- `designs/screens/` — one folder per screen: `code.html` (portable
  markup + token config) and `screen.png` (visual reference).
- `web/src/index.css` — the tokens, reproduced verbatim as Tailwind v4
  `@theme` values.
- `web/src/components/` — the shared kit (§9), consumed by every page.
- `web/src/lib/constants.ts` + `web/src/lib/mock.ts` — UI constants and
  typed dummy data for the scaffolding run.
