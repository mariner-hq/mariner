# Mariner — Design Language & UI Spec

> **Status: draft v0 — proposed direction for the designer.**
> Every token, palette, and pattern below is *direction*, not a decision.
> The designer validates, refines, or overrides it; this doc exists so all
> ~120 sketch prompts (`designs/sketches/`) render one coherent product
> instead of 120 unrelated images.
>
> Companion files: `designs/README.md` (screen inventory) ·
> `designs/sketches/00-design-context.md` (compact shared context).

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

- **Identity** (from the README): *"Your media. Your server. Your rules,
  forever."* A legacy project, donation-funded, never paywalled. Named
  for the sea — the brand has a quiet maritime soul.
- **Voice:** warm, direct, occasionally playful ("This page drifted
  offshore" for a 404); never corporate, never technical-deadpan.
- **Mark:** no logo exists yet — a proposed motif is a **simple wave /
  compass line mark**, used small in the top bar, large on auth and
  guest pages. Open question for the designer (§14).

---

## 3. Color direction (proposed)

Dark-first. One true accent; everything else is near-neutral navy.

| Token | Proposed | Role |
|---|---|---|
| `bg/base` | deep navy `#0B1220`-ish | app background |
| `bg/surface` | +1 step lighter | cards, rail, menus |
| `bg/elevated` | +2 steps | modals, popovers, player overlays |
| `text/primary` | near-white (foam) | headlines, body |
| `text/secondary` | muted blue-grey | metadata, captions |
| `accent` | warm amber **or** sea-glass green | primary actions, active states, progress, focus |
| `success / warning / destructive` | restrained green / amber / red | status only — never decorative |
| `overlay` | black @ 60–80% | hero gradients, modals, player chrome |

Rules:
- **Dark theme is the only v1 theme.** Light theme is deferred; don't
  design it first.
- Accent is used sparingly — one accent per screen, never rainbow.
- Content-rating chips, role badges, and status pills use the semantic
  set but stay muted (tinted surfaces, not neon).
- All text-on-background pairs target **WCAG AA** (4.5:1) at rest, with
  the dark palette doing the heavy lifting.

---

## 4. Typography direction (proposed)

- **UI face:** a clean open-source humanist sans (e.g. **Inter**, SIL
  OFL — license-safe under ADR-029's no-GPL rule). System-font fallback
  stack for the shipped binary (no font bundling in v1).
- **Display:** the same family, heavier weights, generous tracking — no
  second display face in v1 (keeps the single-binary footprint small).
- **Scale:** compact but legible; ~13–14px base UI, 28–40px page titles,
  oversized type reserved for auth/empty states and easy-reading mode.
- **Numerals:** tabular figures for times, durations, sizes, counters
  (progress bars, episode runtimes, storage bars) so numbers don't jitter.
- **Line length:** body text capped (~60–70ch); overviews stay
  readable, never full-width rivers.

---

## 5. Spacing & layout system (proposed)

- **8pt grid** everywhere; 4pt only for icon/label micro-spacing.
- **Card grid:** portrait poster 2:3, episode 16:9, album 1:1 — with
  consistent gutters (16px mobile / 24px desktop).
- **Rows on home:** horizontal scroll strips with edge fade; row
  headers 20px, 2–3 rows visible above the fold.
- **Page max-width** ~1440px, centered; content never hugs ultra-wide
  bezels (TV-sized screens get a larger row height, not more columns).
- **Hit targets ≥ 44px** on touch; rail collapses to icons ≤ 1024px.

---

## 6. Surfaces & elevation

- **Layers:** background → rail/topbar (same bg, hairline border) →
  cards (surface, soft shadow) → modals/popovers (elevated + backdrop
  blur/dim).
- **Cards:** rounded ~10–12px, subtle border + soft shadow; hover lifts
  ~2px and reveals quick actions (play, favorite, menu).
- **Player overlays:** always translucent with a gradient scrim —
  controls never sit on raw video.
- **Poster treatment:** artwork fills the card edge-to-edge (no white
  frames); missing art = wave motif on deep gradient (§8).

---

## 7. Iconography & imagery

- **Icons:** consistent stroke-based line icons (the stack already pins
  `lucide-react`) — 1.5–2px stroke, rounded caps; filled state only for
  active/favorited.
- **Wave motif:** the recurring brand glyph — auth backdrop, empty
  states, placeholders, guest pages. Drawn once, reused everywhere.
- **Empty states:** illustrated (soft, flat, dark-palette) with one
  action. Never a bare message.
- **Avatars:** photos/art-first; initials only as a fallback inside the
  same circular frame.

---

## 8. Motion & micro-interactions (proposed)

- **Skeletons, not spinners**, in grids (poster-shaped shimmer).
- Hover reveals are fast (120–150ms ease-out); page/row transitions
  calm (200–250ms); nothing springs.
- Player controls **auto-hide** (~2.5s idle) and crossfade — never
  snap.
- Progress updates (downloads, scans, party sync) animate gently; live
  feed entries slide in with a quiet "N new" pill.
- **`prefers-reduced-motion`** disables all of the above.

---

## 9. Core component inventory

The shared kit every sketch uses. Anatomy notes here; exact visuals
belong to the designer.

| Component | Notes |
|---|---|
| Button | primary (accent), secondary (outline), ghost, destructive; full-width on mobile |
| Card / poster card | 5 variants (poster / episode / album / person / placeholder), shared hover actions |
| Seek bar / progress bar | one component — trickplay thumbstrip, buffered segment, time counters; tabular figures |
| Chip / badge | genre chips, role badges, rating limits, status pills (active/expired/revoked) |
| Avatar | circular, photo-first, initials fallback; presence dot variant |
| Modal / dialog | centered, elevated + dim, one primary action; used for PIN, share, rematch, forms |
| Menu / dropdown | dark, rounded; item overflow menu (P8.7) is the single per-item action home |
| Toast / banner | top-right toasts (downloads), top bar banners (offline, warnings) |
| Empty state | illustration + headline + one action |
| Skeleton | poster-shaped shimmer for all grids |
| Input / field | dark surface, visible focus ring; labels above, errors inline |
| Toggle / radio / checkbox | used for grants, autoplay, schedules, permissions |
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

1. **Shell** — top bar (logo, search, bell, avatar) + left rail;
   admin group lower in the rail; bottom nav on mobile (P2.x).
2. **Home** — vertical stack of horizontal rows, continue-watching on
   top (P3.x).
3. **Library/browse** — header + toolbar + responsive poster grid
   (P4.x).
4. **Detail** — hero backdrop + poster + meta + action bar + cast/rows
   (P5.x).
5. **Player** — full-bleed video, minimal chrome, overlays on demand
   (P7.x).
6. **Admin** — dense-but-calm tables/cards; forms as modals or
   two-column pages (P10–P12).
7. **Guest** — app-stripped-to-essentials: one scope, one action
   (P13.3–P13.4).
8. **Auth / first-run** — centered single-card screens over the
   maritime backdrop (P1.x, P15.x).

Breakpoints: desktop ≥ 1280 · tablet 768–1280 (rail collapses, grids
shrink) · mobile < 768 (bottom nav, stacked cards, sheet menus).

---

## 12. Persona-aware rendering

Same language, different rooms:

- **Admin:** everything — users, shares, webhooks, settings, health.
- **Standard user:** browse, search, play, collections, requests; no
  admin surfaces exist in the rail, not even greyed out.
- **Kid:** simplified rail, warmer palette, no ratings text, PIN gate
  (P1.6) for over-limit content; screen-time limits later (P10.4).
- **Guest:** no rail, no profile, no search — the token's scope and
  nothing else; distinct expired/revoked states (P13.3).

---

## 13. Accessibility

- WCAG AA contrast on all text; focus rings visible in both themes.
- Full keyboard + arrow-key navigation; player has a shortcut set.
- `prefers-reduced-motion` respected globally.
- Text scales to 200% without breakage; "easy reading / grandparent
  mode" (P16.7, MAR-089) is a supported variant of the shell.
- Interface language is a per-profile setting (i18n-ready strings
  module; MAR-088) — layouts survive +40% text length (German/French).

---

## 14. Open questions for the designer

1. Wave mark vs. compass mark (or both)? Logo lockup at 16px / 96px.
2. Accent: warm amber (cozy, cinema-lobby) vs. sea-glass (on-brand,
   cooler)? Pick one and defend it.
3. Typography: keep single-family Inter, or pair a display serif for
   auth/empty states?
4. Poster placeholder: wave motif on gradient — gradient direction,
   tile texture?
5. Light theme: confirm deferral to post-v1.
6. Player overlay density: how much chrome on TV-sized screens vs.
   desktop?

---

## 15. How this maps to the prompt pack

- `designs/README.md` — the inventory: which screens exist, backend
  status, do-first order.
- `designs/design.md` — this file: the language the designer applies.
- `designs/sketches/00–17` — one prompt per screen/state, written to be
  pasted into Google Stitch. When a prompt and this spec disagree,
  **this spec wins** — fix the prompt, not the design.
