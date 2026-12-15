# Mariner UI v2 — Hearth migration guide

**Audience:** the engineer implementing the redesign and the reviewer accepting it.
**Deliverable:** the existing Mariner web application, with one responsive design, real data and working interactions. This document is the handoff. No local prototype, screenshots, chat history or tracker access is required.

## 1. Read this before opening the editor

Hearth answers three questions as soon as someone comes home: **What was I watching? What can I listen to? Who can I watch with?** Put those choices together, above the library. Make the most likely next action unmistakable. Let someone who has just installed their first server, someone with only music, and someone using a remote get equal value.

**Decided:** keep Hearth's composition, music and shared viewing as first-class destinations, and one design across themes. Restore Mariner's own palette, mark, typography, spacing and motion. The samples A–E were experiments. Neither their colors nor their names are new built-ins. In particular, do not copy the peach/plum background, bright mint, skewed movie typography, imitation logo, giant corner radii or invented household activity.

**Proposed implementation defaults:** the measurements, default top navigation, hero replacement, ordering and fallback choices below are the working specification for the first review. The owner has additional notes pending. At checkpoint 1, record any corrections **here** before propagating them. Do not treat a prototype screenshot as approval of a conflict with `designs/design-system.md` or an ADR.

**Boundary:** web UI, built-in theme styling, and UX tests. Preserve the existing permission model, admin theme import, routing, media services and playback protocols. Native iOS, Android and TV binaries are separate deliverables; this work defines a design they can implement. A browser at TV resolution is not proof of native remote support. No second renderer, theme scripting, new ranking system, new upload roles, or production demo content.

### Definition of done in plain English

On a real server a viewer can resume a video, open an album, play music while browsing, enter a visible watch room, return to where they started, and change theme without losing access to any feature. All other pages look like the same product. The screen still works with no art, no watch history, one library, limited permissions, large text, reduced motion, a keyboard, a touch screen and a directional remote. An administrator can still manage the server. No interaction merely changes an icon to pretend work occurred.

### How to use this guide

1. Follow sections 2–5 to establish the baseline, visual target and data rules.
2. Implement the numbered slices in section 6 in order. Keep each independently reviewable. For each slice: write or adapt the behavioral tests, implement the smallest complete change, run the focused tests, inspect the real UI, run section 9's scoped gate, then review the diff. Stop on an unexplained failure.
3. Use the tables in sections 7–9 as the release checklist. Check boxes in the implementation PR, not by marking this specification complete in advance.
4. If a capability is missing, use the explicit fallback below and report the gap. A fallback makes an intermediate change safe to review; it does not make an unimplemented acceptance criterion pass.

## 2. Establish a reproducible baseline

Paths are relative to the repository root unless prefixed with `web/`. Names under **Create** are proposed files; do not assume they exist. Start from a clean branch. Preserve any unrelated changes.

### 2.1 Rules and tools

- Read `AGENTS.md`, `.agents/context.md` if present, `.agents/decisions/founding-premise.md`, then `.agents/decisions/README.md` and the applicable frontend ADRs. In particular: 031–058, 060, 064–065, 076, 082 and 089. Read `designs/design-system.md` and `designs/sketches/00-design-context.md` through `07-video-player.md` for current behavior. Use the remaining sketches for the flows you touch.
- Use the repository Rust toolchain, Node ≥26 and the pnpm version pinned in `web/package.json` (11.7.0 at planning time). Follow `README.md` for local server prerequisites and first account setup. Use disposable test libraries and accounts, not personal server data.
- In a terminal at the root, run these **one at a time**. Read the actual address Vite prints. The dev server proxies `/api` to the binary on port 7797.

```sh
git status --short
git rev-parse HEAD
cd web
pnpm install --frozen-lockfile
pnpm run build
cd ..
cargo run --bin mariner
```

In another terminal at the root:

```sh
cd web
pnpm run dev
```

In a third terminal at the root:

```sh
bash scripts/verify.sh --scope=web
```

Record the starting revision and any failing baseline check before editing. A dependency install or server startup failure is a setup problem; do not work around it by wiring the UI to fake data.

### 2.2 Fixtures and evidence

Build the following **test cases**, using local media you may use for testing. Use `web/src/test/factories/`, `web/src/test/mocks/` and `web/src/test/render-page.tsx` for automated equivalents. Keep test-only values out of production modules.

| Case | Arrange | What it proves |
|---|---|---|
| Full household | Two authorized accounts, two movie libraries, TV with several episodes, an album and a loose song. Start a movie, stop partway, finish an episode, favorite a different item. Have the other account create a lobby. | All three cards, distinct libraries, resume, up next, favorites, real room discovery. |
| Cold | Admin with no libraries; then one library before scan; then scanned content with no history. Repeat as a non-admin. | No false empty state, no admin actions for viewers, worthwhile first visit. |
| Sparse | Music only; TV only; one item; no room; missing art; no duration; untagged and missing files. | No dead cards, fabricated labels, invalid progress or unusable holes. |
| Restricted | Different library access and rating restrictions between accounts; PIN override on/off; kid and simple navigation; guest link. | No content, names, art or controls inherited from another session. |
| Stress | Long translated strings (+40%), long unbroken title, 200% zoom, large library, bright white and near-black artwork, delayed/failed requests. | Wrapping, focus, contrast, loading and recovery. |

Before changing anything, use `web/src/router.ts` and `web/src/routes/` to list reachable pages in the PR. Record screenshots of Home, library, detail, player, profile appearance and one dense admin page at 390×844, 1440×900 and 1280×720. Record request counts on a cold Home load and after navigating away/back, a browser performance trace and a production build size. Use the same media, browser, machine, connection profile and zoom for comparison. Keep captures free of credentials and private media.

## 3. Visual contract: Hearth in Mariner colors

### 3.1 Paint by role, never by theme name

The right column is a **reference for review**, not CSS to paste into a component. The live sources are `themes/mariner-dark.json`, `themes/mariner-light.json` and the `:root` / `@theme inline` layers of `web/src/index.css`. Resolve the actual package at runtime. Use named Tailwind utilities and `cn()`. Look up the mapping in `index.css` before assuming a utility exists.

| Use | Token role | Dark reference |
|---|---|---|
| Canvas, including behind transparent body | `surface` | `#131314` |
| Maritime depth, missing art, auth and quiet top wash | `primary-container` | `#0B1220` |
| Resting tiles, inputs, neutral music panel | `surface-container` | `#201F21` |
| Navigation and raised controls | `surface-container-high` | `#2A2A2B` |
| Titles / supporting copy | `text-foam` / `text-muted` | `#F8FAFC` / `#94A3B8` |
| Primary action, selected state, progress, focus | `accent-sea-glass` / `on-primary` | `#14B8A6` / `#2A3040` |
| Over media | `on-media` / `overlay-scrim` | `#F8FAFC` / black at 70% |
| Errors and warnings only | `error` / `warning` | `#FFB4AB` / `#FBBF24` |

**Important:** the generic dark `primary` is `#C0C6DA`, not sea-glass. Use the existing `Button` accent treatment for the primary CTA. In the light package the accent is `#115E59` with white on it. Do not globally swap `primary` and `accent-sea-glass`. Check the **rendered** contrast of every pair. On artwork use a dark scrim behind text in both light and dark themes; strengthen it or use an opaque backing if a white frame fails. A bright photo is not an excuse for unreadable controls.

The default canvas is mostly neutral. Fade navy into the surface behind the welcome area; the imagery supplies the other colors. No fixed purple, amber, rainbow gradients or glow on controls. Use `MarinerMark` for Port Light, `MarinerSpinner` for loading and `WavePattern` for decorative backgrounds. Use the existing Lucide icon set. Never replace the artwork with a second UI palette.

### 3.2 Typography, geometry and motion

| Element | Use |
|---|---|
| UI family | `font-sans` from the package: Inter with the shipped system fallback. No downloaded prototype fonts. The film's own key art may contain lettering; do not recreate title logos as CSS. |
| Welcome / lead title / row heading | `headline-lg` 32/40/600, `display-hero` 40/48/700, row heading 20px using existing `MediaRow` treatment. Phone: `headline-md` 24/32 for welcome, `headline-lg` for lead. |
| Card titles / body / captions | `headline-md` 24/32/600, `body-lg` 16/24 or `body-md` 14/20, `label-md` 12/16/500. `numeral-data` for time. Never shrink to fit; wrap or reorganize. |
| Geometry | 8px rhythm, 4px micro-gaps. Shell gutters 16px phone / 24px desktop, applied **once**. Tile padding 16px phone / 24px desktop. Gap 16px phone / 24px desktop. Start at 24px between sections; 16px heading-to-content. Use named theme spacing and density. |
| Shape | `rounded-xl` for principal cards (12px default), `rounded-lg` for art (8px). Native controls may retain platform shapes. Subtle outline and elevation; no white poster frames. Honor package radii. |
| Images | Portrait poster 2:3, episode 16:9, album 1:1. Reserve space before load. Prefer backdrop for landscape surfaces. Never distort faces or turn a portrait into a stretched landscape. Use the wave fallback if unusable. |
| Motion | Hover/focus feedback 120–150ms ease-out, scene changes 200–250ms. Existing optional pointer-only ambient wash at ~15%, 300ms. No autoplaying triptych, parallax, springs or dependence on hover. OS **or** package reduced motion turns off decorative motion and timed changes, including JS. |

Keep the `.content-main` wrapper. Wide top navigation uses shared 4vw desktop insets up to a 150rem cap to match the prototype; retain the narrower cap for boxed themes. Use the actual available content width, not device names, to choose the card arrangement. At ordinary desktop size the first content row should begin within the first viewport. At high zoom, reading and access win over fitting above the fold.

### 3.3 Screen blueprints

The diagrams specify hierarchy and focus order, not pixels. Brackets mean a control. The three top cards are the **watch**, **listen** and **together** cards.

```text
Wide, full navigation
┌──────────────────────────────────────────────────────────────────────────┐
│ Mariner   Home   Libraries   Music   …   Search   Activity   Account    │
│ Welcome back, {display name}.                           [Remote control] │
│ ┌─────────────────────────────┐ ┌──────────────────┐ ┌─────────────────┐ │
│ │ Continue watching           │ │ Listen again     │ │ Watch together  │ │
│ │                             │ │                  │ │                 │ │
│ │      landscape artwork      │ │  square cover    │ │  room artwork   │ │
│ │ Title                       │ │                  │ │ Host · seats    │ │
│ │ S1 E4 · Title · 18 min left │ │ Track            │ │ Title · Lobby   │ │
│ │ [Resume] [Details]          │ │ Artist    [Play] │ │ [Open room]     │ │
│ └━━━━━━progress━━━━━━━━━━━━━━━┘ └──────────────────┘ └─────────────────┘ │
│ Continue watching / Up next                              [page arrows] │
│ [16:9 …]       [16:9 …]       [16:9 …]       [16:9 …]                  │
│ More sections, only where there is data                                │
└──────────────────────────────────────────────────────────────────────────┘

Phone
┌────────────────────────────────┐
│ Mark   [Search] [Bell] [Me]    │
│ Welcome back, …       [Remote] │
│ ┌────────────────────────────┐ │
│ │ Watch: art, label, title,  │ │
│ │ metadata, Resume, Details  │ │
│ └────────────────────────────┘ │
│ ┌─────────────┐┌─────────────┐ │
│ │ Listen      ││ Together    │ │
│ └─────────────┘└─────────────┘ │
│ Next nonempty horizontal strip │
│ [Mini transport if playing]    │
│ [Home] [Library] […] [More]    │
└────────────────────────────────┘
```

| Content width after gutters | Arrangement when all three exist |
|---|---|
| ≥1024px | One row, `1.55fr 1fr 1fr`, equal heights. Starting minimum 352px, grow with content. Center album art up to 224px. |
| 640–1023px | Watch spans both columns; listen and together share the second row. Watch minimum 264px. |
| 336–639px | Watch full width, minimum 224px; equal secondary columns if both fit. At 390px viewport keep both secondary actions visible without horizontal page scroll. |
| <336px, large text or inadequate room | Stack in reading order. Listen may put a smaller square cover beside its text. No truncated action labels. |

For two cards at wide sizes use `1.55fr 1fr` if one is watch, otherwise equal columns. At narrower sizes stack watch plus one; two secondary cards may sit beside each other when both fit. One card fills the row, with bounded text and art. Zero cards means zero wrapper, heading gap or skeleton. Use intrinsic sizing (`min-width:0`, wrapping, minimum heights, not fixed heights). Create named utilities for this geometry only when existing utilities cannot express it, and document them in the design system.

**One interaction model:** no clickable card wrapping a button. Title/art links open detail; primary actions are separate buttons. Give all controls accessible names that include the item when ambiguous. Each card has one concise label, one title, context and at most one filled action. Keep the principal watch action sea-glass, others secondary. For an audio-only home, listen may be primary.

## 4. Data and interaction contract

### 4.1 Reuse what exists

| Responsibility | Read before changing |
|---|---|
| Routes and shell | `web/src/router.ts`, `routes/layout.routes.tsx`, `routes/browse.routes.ts`, `routes/party.routes.ts`, `components/shell/AppShell.tsx`, `ShellNav.tsx`, `ShellNavStrip.tsx`, `ShellRail.tsx`, `ShellTopBar.tsx`, `ShellBottomNav.tsx` (paths after the first are under `web/src/`). |
| Home | `web/src/pages/shell/HomePage.tsx`, `hooks/use-items.ts` (`useHomeFeed`), `lib/library-item.ts`, `lib/item-title.ts`, `components/media/MediaRow.tsx`, `ContinueWatchingCard.tsx`, `PosterCard.tsx`, `PosterHoverProvider.tsx`. |
| Session and theme | `features/profile/hooks/use-profile.ts`, `use-easy-reading.tsx`, `features/theming/ThemeProvider.tsx`, `features/theming/lib/theme-contract.ts`, `themes/contract.json` at repo root. |
| Rooms | `features/party/hooks/use-active-parties.ts`, `use-party-presence.ts`, `features/party/components/PartyNavIndicator.tsx`, `WatchTogetherButton.tsx`, `features/party/PartyLobbyPage.tsx`. |
| Playback | `features/player/PlayerProvider.tsx`, `PlayerPage.tsx`, `components/MiniPlayer.tsx` within that feature, `lib/playback-launch.ts`, `lib/media-reducer.ts`, `hooks/use-player.ts`. |
| Contracts | `web/src/types/api.ts`, `lib/client.ts`, `lib/query-keys.ts`, `lib/api.ts`. API declarations and the checked-in spec are generated; inspect, never hand-edit. |

`useHomeFeed()` gets `HomeResponse` from `/api/v1/home` in one request. Preserve the server's ordering (ADR-082). No per-card requests, client ranking, random results or fetch of every library. Additional visible room data comes from the existing party cache. Music detail queries belong on their destination screens, not on initial Home render.

### 4.2 Deterministic card selection

Write pure selectors and test this table first. Inputs are generated types, existing player state and the allowed navigation/capability values. Output is a small **view model** of the selected entries and actions, not a second API schema. A missing value means skip that candidate, not render a fake placeholder.

1. Build a lookup of `libraries` by ID. `continue_watching`, `up_next` and `favorites` contain `ItemResponse`; classify them by accessible `library_id` and the actual library type. For `featured` and `recently_added`, discriminate `LibraryItemResponse.kind` (`movie`, `tv`, `music`); use `isTvEntry`, `entryId` and existing item-title helpers. Never infer media kind from file extension, album presence, or title.
2. **Watch:** first available non-music in-progress video with a usable saved position, else first playable `up_next`, else first ordered featured movie or TV show. If none, omit. For an unknown/deleted library or missing item do not offer Play. For a show, Details only to `/show/$id`. For an episode or movie, Details to `/item/$id`. Use the real episode label. Only show remaining time and progress when duration is known, finite and positive; clamp the fraction to `[0,1]`. Completed or invalid positions never produce a misleading Resume.
3. **Listen:** active authorized music track first, else in-progress music, else first music item in ordered recent rows, else first music favorite, else a link to the accessible music library if one exists. Labels respectively reflect actual state: “Now playing” / “Paused”, “Continue listening”, “New in music”, “Favorite”, “Browse music”. Do not call a new scan “Recently played”. Use available poster or wave artwork. No artist/album request for a Home tile. Album ID → album details when supported; loose song → item details. No music access → no tile.
4. **Together:** use the list already driving `PartyNavIndicator`. First visible live room, otherwise first visible lobby, in response order. Render `item_title`, `poster_url`, `created_by_name`, optional creator avatar, `seat_count` and localized `state` only. No invented roster. “Open room” goes to `/party/$id`; landing must not silently join or start playback. Other rooms stay available in the existing indicator. With zero rooms, offer “Watch together” for a supported video using the existing creation flow, or omit if no eligible title. With query failure do not claim no rooms; omit this optional card and expose retry in room discovery. Never let a secondary failure replace the feed.
5. **Rows:** remaining Continue watching → Up next → Featured → Favorites → one recent row per library in feed order. Promote once: remove the selected item only from its source section, keyed by type and ID, not text. Leave intentional membership in favorites and per-library rows intact. Preserve every additional featured entry in a navigable rail, including whole shows. Never discard an item because art is missing on user-action rails. No empty headings. Keep music visually square and give music-only households an uninterrupted music surface.
6. **Theme roles:** `hero:cinema` uses the full composition; `simple` uses the same actions with shorter text and solid backings, no wash; `none` removes the entire spotlight area, retains **all** source items in rows, and leaves Music and Rooms reachable via navigation where permitted. Do not consume a promoted entry when its card is hidden. `cards`, `content`, `nav`, `navSet`, `targets`, `density`, `motion`, `chrome`, `focus`, `typeScale` remain meaningful. Layout preferences do not grant permission.

**Preserve resume semantics:** `HomePage` already passes `position_seconds` and `duration_seconds` through `setPlaybackLaunch` before navigating to `/player/$id`. Reuse that behavior, including the existing resume dialog. Do not issue a second progress query, auto-play on render, pass a show ID to the player, or reuse another item's position. Up next starts without a saved position.

### 4.3 State matrix

| Condition | Required result |
|---|---|
| First load | Stable skeleton matching chosen layout; reserve image sizes. No setup CTA, greeting with a placeholder name or fictitious room. |
| Background refresh | Keep valid same-session content and focus. Do not blank the page or move an active control. On permission/session change discard stale protected content immediately. |
| Failed Home request | Existing localized `ErrorState` with retry via feed refetch. No “empty library” messaging. |
| No libraries | Preserve `WelcomeTour`. Admin gets `/setup`; viewer gets existing ask-owner message. |
| Libraries but no items | Admin gets `/admin/libraries`; viewer gets existing waiting message. |
| Items but no usable rows | Offer authorized library browsing; do not tell the owner their data is gone. Check all arrays, including up-next-only. |
| Image fails, very long title, missing metadata | `ArtImage`/`MissingArtwork` fallback; readable title; omit unknown metadata and separators. Full accessible name. No broken icons, paths, `NaN`, fake scores or hardcoded “4K”. |
| Room disappears or permission changes | Remove stale action, restore focus to nearest surviving destination. Preserve existing lobby errors and leave handling. |
| Pending mutation or rejection | Prevent duplicate submission, show real pending state, restore previous state and actionable error on failure. Never simulate success. |

## 5. Engineering boundaries

- Keep React, TypeScript, Tailwind v4, TanStack Router and TanStack Query. Use `@/` imports, type-only imports as appropriate, no `any`, unsafe assertions, floating promises, new lint suppressions or inline layout objects. Dynamic values such as progress use the existing `cssVars`/named utility convention in ADR-050. Inspect `web/src/lib/strings.ts` and add every new visible string, accessible label, plural and error there.
- Pages coordinate hooks and navigation. Components receive narrow props and callbacks. Pure selectors compute derived state during render. URL state lives in validated router search params; server state in Query; short-lived UI state in the closest component. Keep session handling at the existing boundary. No new global store for Hearth and no effect copying a query result into state.
- No `fetch` from a component, page import of `lib/client` or `lib/mock`, or handwritten network interface. Hooks use generated `client`, `assertOk`, generated DTOs and centralized query keys. Use existing request cancellation, stale time, permission and cache invalidation patterns. Do not persist the last household's data in unscoped browser storage.
- Reuse `components/ui` for domain-neutral primitives. Media actions belong in `components/media` or their owning feature. Avoid one configurable “everything card”. Use semantic sections, links for navigation, buttons for actions. Files match exports (`PascalCase.tsx`, `use-kebab-case.ts`, matching tests). No copy of prototype JS, CSS, remote fonts, Unsplash files, hardcoded arrays or device switcher in the app.
- Keep account, playback, event stream, dialog and query providers mounted at their existing boundaries. Never key the app or player by theme. No extra `<audio>` running beside the existing player. A timer may render progress but cannot be the source of playback truth.

## 6. Implementation slices

### 0 — Inventory and resolve design conflicts

- [ ] Complete section 2. List each current Home, player, shell and detail interaction with a destination in v2. Include favorite, trailer, admin edit, download, subtitle, collections, party, remote, activity, search shortcut, Easy Reading, admin and sign-out.
- [ ] Record these intentional proposals in the PR: `mariner-dark` top navigation instead of rail; static Hearth composition instead of the rotating cinema hero; discovery moved to a rail; cover-cropped artwork only where suitable; variable card count and row order. The current design system §§5, 8 and 11 specify different behavior. Do **not** silently overwrite their tests.
- [ ] Inspect `themes/*.json` inheritance. Write down the effective layout of all ten before touching the parent. Decide which presets must explicitly keep their rail or other inherited values. Preserve the theme schema and the original default ID.

**Pass:** before captures, behavior table, conflicting rules and proposed deltas are visible to the reviewer.

### 1 — Prove the identity before broad changes

**Create** an isolated development/test rendering of the real new components with existing test factories. Use a disposable local harness, not a production route or a second app. Start with one populated case, one missing-art case and a music-only case. Reuse production shell, fonts and controls. Build the first card structure from section 3, not from demo CSS.

- [ ] Show the **same content** at 390×844, 1440×900 and 1280×720 in `mariner-dark`, then one phone in `mariner-light` and one high-contrast large-text sample. Include a detail screen and album screen. Compare with the baseline side by side.
- [ ] Check that the mark, Inter hierarchy, navy/neutral depth and sparse sea-glass actions read as Mariner even with artwork hidden. Show focus on Resume and the no-history state. Ask the owner for the pending notes now. Record approved changes here; settle top nav, artwork fit, density and row placement before continuing.
- [ ] With approval update `designs/design-system.md` and affected existing sketches in the implementation change. Reconcile ADR-089's extraction parity requirement with the intentional redesign: preserve the baseline for comparison; document any actual rule change via the repository ADR process before changing its enforcement. Do not exempt new code from guards.

**Pass:** the owner can recognize Mariner and identify what to do next without explanation. Until then, revise this slice only.

### 2 — Theme layer and shared controls

**Edit:** `web/src/index.css`, `themes/mariner-dark.json`, other affected built-ins, `web/src/features/theming/__tests__/theme-package.test.ts`, existing `components/ui` primitives as needed.

1. Map section 3 roles to existing tokens. Derive a quiet wash from `primary-container` → `surface`; non-art panel from `surface-container-high` → `surface-container`. Flat chrome uses the solid surface. Prefer no new tokens. If genuinely necessary, add a semantic `:root` default, map to `@theme inline` by variable, mirror in the default package, document the role and check light/contrast overrides together. No literal per-theme colors in components.
2. Keep `themes/contract.json` schema 1 and current limits. Do not introduce a Hearth layout enum, raw CSS requirement or package-ID branch. The current renderer interprets `hero`; themes select values. Preserve the server boot script, session resolution, inherited packages, sanitized CSS, disabled engine and fallback. Test an uploaded minimal extension of each base plus a custom layout.
3. If approved, set the default package's `layout.nav` to `top`. Check every `nav:"rail"` assumption in theme tests, shell fallbacks, fixtures and server tests. Change only expectations about the resolved default; explicitly test rail with a rail package. A theme with no overrides must still boot consistently. Keep an existing preset's distinct navigation by declaring it explicitly if inheritance would change it unintentionally.
4. Review `Button`, `Card`, `Dialog`, `DropdownMenu`, `Popover`, `Input`, `Skeleton`, `Progress`, `ArtImage` and focus styling in isolation. Change a shared primitive only for a shared requirement. Retain all variants, disabled/loading semantics, keyboard interaction, focus restoration and semantic error colors.
5. Check every built-in: `mariner-dark`, `mariner-light`, `midnight-cinema`, `forest`, `paper`, `vaporwave`, `turtle`, `kid`, `grandparent`, `high-contrast`. Keep their distinct intent. Resolve unreadable controls by fixing paired tokens. Test `showRatingText`, large targets and Easy Reading with the real provider.

**Pass:** refresh, login/logout, changing themes and disabling the engine render the expected theme before paint or the documented fallback. No flash of the prototype palette. All existing token parity, sanitation and contrast tests still provide meaningful coverage.

### 3 — Shell and navigation

**Edit:** `web/src/components/shell/` and its tests. Keep `AppShell` as the owner of the skip link, `#main-content`, `Outlet`, collapse state, activity, Easy Reading, onboarding hooks and party presence.

- [ ] Drive every navigation variant from `ShellNav.tsx` and `navFor`. Add the music destination only once it resolves (slice 5). Keep Libraries as the canonical route; optional Movies/TV shortcuts select a real authorized library via validated `/library` search state. For multiple matching libraries show a picker, not an arbitrary hidden choice. No invented `/movies` endpoint.
- [ ] Top layout: one aligned desktop header with existing logo, primary destinations, search, party, activity and account. Move overflow to a labeled menu **before** items collide. Preserve Cmd/Ctrl+K, focused search, profile, Easy Reading and admin access. No duplicate top bar plus full second header. Keep rail/collapse, tile and bottom choices operable for packages that request them.
- [ ] Phone: compact top bar with mark, search, activity and account; bottom primary controls and More for permitted overflow. Make Music reachable without scrolling. Keep admin reachable but role-gated. Align fixed bars, sheet actions and mini-player with safe areas. No duplicate remote shortcut. Use `/remote` and a neutral label unless a real session supplies a device name.
- [ ] Source greeting from the same authorized profile/display-name fallback as the shell, through composition or a shared narrow hook. Use a neutral welcome when missing. Do not fetch a second profile or hardcode a name. Centralize boot fallback resolution; never introduce new `profile.kind` UI branches. Test restricted navigation during delayed/failed boot.

**Pass:** visit every original destination using keyboard and phone widths, including hidden-overflow actions. One current-page indicator, one main landmark, no overlap, no dead links. Shell navigation does not restart a stream or duplicate polling.

### 4 — Hearth Home

**Keep:** `web/src/pages/shell/HomePage.tsx` as route coordinator. **Create under `web/src/features/home/`:** `lib/home-sections.ts` for tested pure selection, `components/HomeSpotlight.tsx` for placement, `WatchCard.tsx`, `ListenCard.tsx`, `TogetherCard.tsx` and `__tests__/`. Move existing logic only when it gains a clear owner. No API layer in this feature if the existing hooks suffice.

1. Test the section 4 matrix using factory objects. Assert source arrays remain unmodified. Keep missing-art user actions. Reuse `itemDisplayTitle`, `episodeContextLabel`, `POSTER_ASPECTS` and the existing art chain.
2. Replace the old spotlight in `HomePage` with the selected cards. Preserve `WelcomeTour` in existing successful/empty states, role-aware empty actions, retry, loading, `usePosterDefault` cleanup and player launch. The optional wash follows the **actually visible** lead; clear it when no lead, reduced motion or flat chrome. Do not leave an invisible carousel timer running.
3. Share `partyKeys.lists`. Inspect which component already owns polling. Prefer a single polling owner with the other surface reading its cache (`useActiveParties` supports `refetchInterval:false`); ensure discovery still updates when the indicator is hidden. Do not add a room SSE connection just to show a card. Reserve space while resolving an eligible room, but do not delay the feed for it.
4. Recompose `MediaRow` in the specified order. Preserve horizontal scrolling, touch pan, edge padding, paging arrows, keys, accessible names and independent row positions. A “View all” link needs a real complete destination. Otherwise retain paging only; never send an unrelated section to a generic library.
5. Remove `CinemaHero`/`SimpleHero` only after searching all consumers and transferring useful behavior, tests and documented roles. The old carousel's favorite and details actions must still be reachable. Delete dead styles and timers only after verifying no other screen uses them.

**Pass:** extend `HomePage.test.tsx` and `HomePage.onboarding.test.tsx`. Test movie resume, unstarted episode, show-only featured, music-only, no hero, one/two/three cards, multiple libraries, only up-next, room closing, and each loading/error/empty branch. Verify network panel: one feed request per cold load, no per-card API fan-out, no duplicate presence channel.

### 5 — Music and persistent transport

This is the largest functional gap. The visual sample simulated albums, play, shuffle, skip and “recently played.” Existing music catalog APIs do **not** prove that the browser can play every track or that a listening history exists.

**First run a capability check.** Using a real authorized audio file, trace item launch → `PlayerProvider` → transport → progress → route change → end. Check a supported direct-play file, an unsupported source, an album track, a loose track and a restricted account. Inspect `web/src/lib/client.ts` under `music`, `web/src/types/api.ts`, `crates/api/src/routes/catalog/music.rs`, and current player tests. Record which playback paths actually work. If a required media capability is missing, document the exact failing case and request a separately scoped decision; do not guess a streaming endpoint, transcode format or API field.

**Create:** `web/src/features/music/{components,hooks,lib,__tests__}/`, `MusicPage.tsx`, `AlbumPage.tsx` and `web/src/routes/music.routes.ts`. Proposed **web** routes `/music` and `/album/$id` are new, not current API paths. Follow `browse.routes.ts` and register children under `shellRoute` in `web/src/router.ts`. Add tests for route parsing, deep links, auth and Back.

| Screen | Source and implementation |
|---|---|
| Music landing | Use accessible `kind:"music"` library entries for square recent art; link to the actual library browser for all songs. Use `client.music.artists` for artists and the corresponding artist/album operations on selection. Preserve loose tracks. Do not fetch every artist's albums on initial render. |
| Album | Read `/api/v1/albums/{id}` and paginated `/api/v1/albums/{id}/items` through `client.music.albums` in hooks. Add scoped keys in `lib/query-keys.ts`. Verify generated pagination parameters and response shape. Preserve server track order. Album DTO has no guaranteed cover URL: use authorized track art if present, else wave fallback. |
| Track list | Label by real title, track number if present, artist if known, duration if valid. Current track uses text/icon plus color. One accessible play/pause button per track. Loading next page must not reorder or duplicate tracks. Empty, error, forbidden and missing album each need a recovery path. |
| Player | Reuse `PlayerProvider` and extend its existing transport/mini-player presentation with an audio variant. No duplicate media element, progress writer or independent global volume. Artwork/title open album or track. Give transport controls labels and disable unavailable operations. |

**Queue rules:** keep an in-memory ordered queue of permitted item IDs and a cursor in the player boundary. Unit-test pure transitions. Single song → single item. Album Play starts at the first track; a track click starts at that index. Fetch following pages as needed before crossing a page boundary. Shuffle once per user request, without repetition; do not silently shuffle only the first page. If the full album cannot be obtained, show a retry or explicitly label a limited action. Previous/next move within the queue; disable at the ends. Natural end advances once, stops at the last track. A failed next track shows retry/skip, not an infinite loop. Ignore stale loads after a new selection. Keep the same active track through shell navigation. Pause/close on explicit intent, stop on sign-out or access loss, clear queue on account change. Starting video/party transfers ownership cleanly; do not play two sources or silently abandon an active room.

**Layout:** album art and metadata side by side on wide screens, stacked on phones; Play album/Shuffle above tracks. Dock compact cover, title, artist and previous/play/next/close above phone navigation; reserve page padding. On TV expose transport in the focus path. Source icons and state from actual media events. A rejected `play()` promise returns to an actionable paused/error state. Do not promise background mobile playback without platform evidence.

**Pass:** prove the full journey with sound on a real browser: Home → Music → album → play → browse Movies → next → return → start video → sign out. Verify no simultaneous audio, false playing indicators, leaked queue, or stale artwork after account change. Add pagination/end/error/permission tests. No “On repeat” or “Recently played” row without data that supports the label.

### 6 — Browse, details and return

- [ ] `web/src/pages/browse/`, `components/browse/`, `components/media/`: keep existing URL sort, filters, search text, history, pagination and loading-more states. Reuse poster/action primitives. Preserve people, genres, seasons, favorites and all collection/playlist entry points. Search should return actual supported result kinds; link music entries to the correct track/album. No hidden filtering based on missing artwork.
- [ ] `ItemDetailPage.tsx` and `pages/browse/components/`: backdrop with scrim → back affordance → title, episode context and real metadata → overview capped at 60–70ch → primary Play/Resume, Watch together, favorite, trailer if available → subtitles, download, collection and existing authorized admin actions → cast, crew, technical information where supported. Keep primary actions visible. Wrap secondary actions or use a labeled menu. Preserve actual existing eligibility rules. No audio-only Watch Together, no technical badge based solely on a file name.
- [ ] `ShowDetailPage.tsx` and `SeasonPage.tsx`: show → season → episode remains navigable. A whole show is not a playable item. Preserve aggregate credits, trailers, thumbnails, progress and current season context. Respect Back to search or originating row rather than always sending users Home.
- [ ] Restore router history, page scroll, horizontal strip position and focus using stable entry/row IDs. Use router restoration if already configured. Otherwise store transient positions per history entry in the shell, not global local storage. After data renders, focus the origin without scrolling it away, then nearest surviving card or section heading. Clear on session change.

**Pass:** keyboard and touch can browse → filter → open → play → return without losing context. Deep links work when loaded directly. Detail action eligibility matches baseline for movie, episode, show, track, admin and limited viewer.

### 7 — Playback, shared viewing and the rest of the app

Migrate in small page groups. For each row, visit the real route with allowed and denied roles, compare before/after, test its primary action and one failure path, verify localization and keyboard order. Do not declare the migration complete after Home alone.

| Area | Work and non-regression check |
|---|---|
| `features/player` | Apply tokenized surfaces to full player, mini-player, settings, resume, next-up, quality, chapter, scrub preview and subtitle controls. Keep the video unobscured. Controls remain visible during keyboard interaction; do not change stream selection, markers, keyboard shortcuts, track sync or existing exit behavior. |
| `features/party`, `pages/party`, `features/subtitles` | Lobby vs live, join/leave, participant state, chat, reactions, reconnect, remote handoff, audio/subtitle selection. Verify two actual clients; opening a card alone must not mutate membership. Do not present a room as a remote device. |
| `pages/collections`, `pages/downloads`, `pages/activity` | Keep list/grid modes, collection editing, smart playlist builder, progress, cancel/retry and read/unread states. Keep identity stable during live updates. |
| `features/profile`, `features/theming`, `features/onboarding` | Theme picker, preferences, PIN, avatar, devices, Easy Reading, tour and replay. Preserve per-account completion. Use the existing admin Appearance page for imports, defaults, deletion and engine switch. No permissions changes. |
| `pages/admin`, `features/media-health` | Keep the admin overview, libraries, scans, storage, users, devices, shares, requests, duplicates, imports, backups, queue, scheduled tasks, sync, webhooks and both settings views functional. No artwork wash behind tables. Dense, readable forms; mobile action menus; table-local scrolling if needed. Validate inputs, preserve confirmation and retry behavior. |
| `pages/auth`, `pages/setup`, `pages/guest`, `features/guest`, `pages/meta`, `pages/errors` | Maritime logo/wave, bounded forms, strong primary action, accessible errors. Guest scopes stay isolated, no household navigation or private Home data. Test expired links, sign-in redirects, offline, forbidden, missing and server-error pages. |

**Pass:** reconcile this list against the actual route tree, including public routes outside the shell. Every entry has a recorded check or named blocker.

### 8 — Cleanup and publication

- [ ] Remove disposable previews, switcher shortcuts, fake users/media, unused branches, obsolete styles and duplicate strings. Search for old component names and verify every removal. Do not remove theme roles, public exports or routes because the default no longer displays them.
- [ ] Keep engineering references in `designs/` synchronized. Document changed user behavior, appearance and screenshots in the sibling `mariner-docs` repo. If unavailable, identify that deliverable explicitly. Check `docs/architecture.md` only for actual serving/data-flow changes. Do not add backend configuration for visual preferences.
- [ ] Run the final matrix and gates below. Keep the preceding passing revision per slice. If a change breaks playback or account isolation, stop rollout and revert the offending reviewed change through normal review. Do not add a permanent legacy UI or reset unrelated work.

## 7. Phone, tablet and TV acceptance

Use the same content model and action names on every device. A native team should be able to implement this with a stack, grid, horizontal list, labeled controls, images and gradients. Preserve reading order when adapting. No behavior should require a CSS blur, hover, DOM coordinates, pointer-only gesture or browser-specific font.

| Target | Required checks |
|---|---|
| 320×568, 390×844 and 412×915 | Test iOS Safari and Android Chrome on a physical device where available. Bottom safe area, landscape notch, virtual keyboard, open sheet, mini-player, long titles, zoom, back action and scrolling. Minimum web touch target 44×44 CSS px; design native targets at least 44pt iOS / 48dp Android. No clipped action or horizontal page scroll. |
| 768×1024, 1024×768 | Rotate, collapse rail, switch themes, verify reflow based on available width. No second navigation landmark for the hidden variant. |
| 1280×720 and 1920×1080 remote | Start with about 5% safe outer margins, 18px minimum principal labels at 720p, 48px action targets and a high-contrast 4px focus treatment. Review from couch distance. Resize proportionally, not by packing more columns. Test with keyboard and actual remote when possible. |
| 1440×900 and 2560×1440 | Shell cap, rail and top variants, one mouse/pointer path and one keyboard-only path. Check 200% zoom. No large blank gutters or overextended text. |

**Focus contract:** retain ordinary Tab/Shift+Tab order and skip link on web. For a remote surface, first intentional focus goes to Resume, otherwise first available primary action. Horizontal movement follows actions then adjacent cards; down moves to the nearest aligned control in the next row; up returns to the previous row or navigation. Scroll the focused card fully into view. Enter selects. Back dismisses the topmost overlay first, then returns to the origin. Restore focus after close/deletion. A disappearing tile must not strand focus on the document body. Focus must be visible over white, dark and moving images. Never trap arrow keys in text fields, sliders, menus, dialogs or the player. Do not detect TVs from width alone. Use native focus systems in native clients; keep web keyboard handling scoped to the relevant composite.

**Native handoff:** publish the same semantic roles, typography steps, icon meanings, card order, empty-state rules and focus destinations. Translate numeric spacing to platform units; treat safe insets, dynamic type and reduced motion as platform inputs. Resolve theme data into supported colors, dimensions and named variants. Native clients do not need to execute CSS. Keep essential information available with flat solid colors and the platform font. No native release claim without testing the respective app.

## 8. Test plan and failure criteria

### Automated behaviors

Use Vitest and Testing Library. Copy the pattern of the nearest meaningful test. Prefer accessible queries and user actions to class snapshots. Provide small typed factory inputs, reset per-test state and avoid timers tied to wall-clock time. Test every new hook, route and component. Suggested file names are under `web/src/`.

| Test location | Minimum assertions |
|---|---|
| `features/home/__tests__/home-sections.test.ts` | All selection fallbacks, invalid duration, no mutation/re-ranking, no duplicated promoted source, no lost rows with hero disabled, roles and missing art. |
| `pages/shell/__tests__/HomePage.test.tsx` and onboarding suite | Skeleton vs error vs empty, authorized CTA, exact navigation target, saved position hand-off, room and music mixed states, no automatic join. |
| `components/shell/__tests__/AppShell.test.tsx` and navigation tests | Top/rail/tiles/bottom; narrow overflow; full/simple/kid; Easy Reading, search shortcut and keyboard return; admin items remain gated. |
| `features/theming/__tests__/theme-package.test.ts`, `use-theme.test.tsx`, `use-themes.test.ts` | Mirror of `:root`, shared schema, built-in contrast, safe inheritance, preview cancel, stale token removal, boot/disabled states. Verify changing theme during playback does not reset session state. |
| Music page/hook and player tests | Ordered pagination, direct album entry, no album/cover, real transport events, failed play, duplicate end event, account teardown, queue ownership and mini-player return. |
| Browse, party and remaining page tests | Data-specific actions, lost permissions, error recovery, focus restoration, no duplicate network subscriptions. Keep existing tests for unaffected behavior. |

### Manual release matrix

1. Smoke all ten built-ins on Home and detail. Test all device widths with dark and light; add high-contrast, kid, grandparent, flat/reduced, large-target, boxed and no-hero at least once each. Exercise a minimal imported package extending dark and a second extending light. Test default, personal override, preview cancellation, theme deletion/fallback, engine disabled and a delayed boot. Confirm a personal change does not alter a second account.
2. Test the section 2 fixtures, including an API error and retry, slow art, keyboard-only navigation, a screen reader pass, 200% zoom and +40% strings. Verify accessible labels, logical headings, non-color status cues, visible focus, and no movement with either reduction setting. Measure rendered text contrast ≥4.5:1 and significant control/focus contrast ≥3:1. Inspect scrims on actual photos.
3. Measure with the same production build procedure and data as the baseline. Compare three cold runs and one warm return; record the median and any outlier. Target LCP ≤2.5s, CLS ≤0.1 and typical tested interaction delay ≤200ms as lab goals, not a field-performance claim. Investigate regressions before sign-off. Check playback startup, scrolling a large catalog and repeated route changes for duplicate requests, orphaned listeners and retained media elements.
4. Browser network evidence: no new third-party dependencies on page load; one Home feed, no row-by-row metadata queries, no duplicate room poll or SSE stream. Load visible lead images first; lazy-load offscreen covers. Keep the last known valid dimensions during skeleton → image transitions. Verify art failure recovery without request loops.

**Release blockers:** unauthorized content, broken login/boot, a stranded focus path, inaccessible primary action, missing destination, broken resume, dual playback, pretend transport/room success, incorrect theme fallback, unreadable controls, or a failing required gate. Record unresolved product decisions instead of silently choosing a permanent workaround.

## 9. Commands and handoff

From `web/`, examples for quick feedback during development:

```sh
pnpm exec vitest run src/pages/shell/__tests__/HomePage.test.tsx
pnpm exec vitest run src/components/shell/__tests__/AppShell.test.tsx
pnpm exec vitest run src/features/theming/__tests__/theme-package.test.ts
pnpm run typecheck
pnpm run lint
pnpm run test
pnpm run build
```

After a build, with Chrome installed, capture built-in fixture images to a disposable directory:

```sh
THEME_FIXTURE_OUT=/tmp/mariner-hearth-fixtures pnpm run themes:fixtures
```

`web/scripts/theme-fixtures.mjs` renders a **representative shell**, not the real Home page. Review its assumptions when changing the default layout. Keep the fixture representative and separately capture the actual routes. Set `CHROME_BIN` to your installed Chrome binary if needed. Do not overwrite the sibling documentation site's screenshots during exploratory runs.

From the repository root after each slice:

```sh
bash scripts/verify.sh
```

If a theme-only change was classified as docs/guards only, explicitly run `bash scripts/verify.sh --scope=web` too. If an ADR changed, regenerate its index with `python3 scripts/adr/adr.py index --write`, run `python3 scripts/adr/adr.py check` and `bash scripts/adr/run-guards.sh`. If a separately approved API change becomes necessary, follow the mixed-scope instructions in `AGENTS.md`, regenerate via `bash bin/gen-openapi.sh` then `pnpm run codegen` from `web/` before verification. At the final release candidate run `bash scripts/verify.sh --all` and review CI results. Do not suppress failed checks or label an unrun device test as passed.

### Copy into the implementation PR

```text
Starting revision / final revision:
Owner feedback incorporated and design conflicts resolved:
Routes checked (include public, admin and guest):
Before/after captures: desktop / phone / TV / album / detail / dense form:
Built-ins and imported theme checks:
Keyboard / remote / screen reader / reduced motion / zoom:
Real media tested: resume / next / album / queue / mini-player / party:
Permissions and account-switch test:
Home requests, performance and build-size comparison:
Commands run and results:
Documentation updated:
Remaining gaps, untested devices, owner and next step:
Last passing revision for rollback:
```

The reviewer should be able to reproduce the primary journey from this document and the repository alone. If they need a private demo file or verbal explanation to know what should happen, add the missing decision to this guide before handoff.
