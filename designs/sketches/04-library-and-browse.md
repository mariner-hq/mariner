# 04 — Library & Browse

Poster grids, item cards, sorting/filtering, and the browse surfaces:
genres, people, shows/seasons, music. Backend shipped for all of these
(MAR-014/016/017/018/019/020/021). The expiring-calendar, public page, and
live-TV guide are planned (MAR-056, MAR-094, MAR-051).

---

**P4.1 — Library grid**
**Prompt:** A dark page with a library header — name ("Movies"), item count,
and a sort/filter toolbar on the right — above a responsive grid of
portrait poster cards, evenly spaced with generous gutters. Scroll reveals
more posters below (infinite/load-more). Cinematic, art-forward.
**Covers:** movie library, desktop; variants — TV library (same grid), music
library (square album art), tablet 2–3 columns, mobile single-column.
**Key elements:** pagination/load-more is quiet, never a jarring button;
hover on a card reveals play/favorite/menu; the toolbar reflects the
current sort.

**P4.2 — Item card variants**
**Prompt:** A flat showcase of the five card shapes on a dark background,
each with a soft shadow and rounded corners: (1) portrait poster card, (2)
landscape episode card with a thin progress bar, (3) square album card with
a play glyph, (4) a person card with a circular headshot, and (5) a
missing-art placeholder — a gentle wave motif on a deep gradient with the
title in quiet type. Hover state shown on the poster card: a centered play
button and small corner icons (favorite, overflow menu).
**Covers:** all browse surfaces; desktop; variants — focused/selected state,
disabled state (kid-locked item, subtle lock overlay).
**Key elements:** the placeholder is tasteful — no broken-image icon, ever;
the hover actions are identical across card types (consistency); card
aspects: poster 2:3, episode 16:9, album 1:1.

**P4.3 — Sort & filter toolbar**
**Prompt:** A slim toolbar above a grid: left, a row of filter chips (All,
Movies, Shows, Music, or genre chips); right, a sort dropdown (Recently
added, Rating, Year, Title, A–Z) and a grid/list view toggle. Active chip is
filled in the accent color; the dropdown is a clean dark menu.
**Covers:** library and browse pages, desktop; variant — mobile: chips
scroll horizontally, sort folds into a bottom sheet.
**Key elements:** sort options match the shipped API (added, rating, year,
title); filters never fight the parental rating filter already applied
server-side.

**P4.4 — Genre page**
**Prompt:** A browse page for a single genre: a large genre title ("Science
Fiction") over a soft gradient header, a count line ("48 titles"), and the
standard poster grid below. Clean, minimal, art-forward.
**Covers:** shipped (MAR-019), desktop + mobile.
**Key elements:** navigating back keeps the previous library context;
breadcrumb or back affordance present; counts reflect the viewer's parental
filter.

**P4.5 — People directory & person credits**
**Prompt:** A headshot grid of actors/directors (circular portraits, name
underneath), then a person detail page: large headshot left, name and a
short filmography list right, with a "Cast in" grid of poster cards below
and a "Directed" row where relevant.
**Covers:** shipped (MAR-020), desktop; variant — person card without a
headshot (initials in the same circle).
**Key elements:** cast roles show character names; crew roles show jobs
(Director, Writer); credits are grouped cast vs crew.

**P4.6 — Shows directory**
**Prompt:** A browse page of TV shows: landscape/portrait poster cards with
show titles and a small "3 seasons · 42 episodes" line under each. Hover
shows the play/favorite actions like every other card.
**Covers:** shipped (MAR-017), desktop + mobile.
**Key elements:** tapping a card goes to the show detail (P5.2), not the
player; episode counts update as libraries scan.

**P4.7 — Music browse (artists → albums → tracks)**
**Prompt:** A music library: a grid of square artist tiles, then an album
detail page with a large square cover, artist name, track list with
durations and play-all button, and per-track hover states. The player bar is
visible at the bottom of the screen.
**Covers:** shipped (MAR-018), desktop; variant — track list playing state
with an animated equalizer glyph on the active track.
**Key elements:** album art dominates; "Play all" and per-track play are
both present; artist page shows albums plus a top-tracks list.

**P4.8 — Expiring-content calendar (planned, MAR-056)**
**Prompt:** A monthly calendar view where certain days carry small content
badges: a poster thumbnail with an "Expires in 3 days" tag. The current
month's grid is clean and dark; tagged days show a subtle accent ring.
**Covers:** planned feature; desktop; variant — list view of "Expiring soon"
instead of the grid calendar.
**Key elements:** expiry dates come from metadata the server tracks; tapping
a badge opens the item detail; past days are muted.

**P4.9 — Read-only public library page (planned, MAR-094)**
**Prompt:** A shareable, minimal version of a library grid: no top bar, no
rail, no admin anything — just a quiet header with the server/library name,
a poster grid, and a small "Powered by Mariner" line in the footer. The
design should read as "a public gallery", not an app.
**Covers:** planned feature; desktop + mobile; variants — empty public
library, item detail view for a public link.
**Key elements:** no search or accounts for anonymous visitors by default;
links are read-only (no favorites/collections for anonymous).

**P4.10 — Live TV guide (planned, MAR-051, v2)**
**Prompt:** A TV-guide grid: channels down the left edge, a horizontal
timeline of program blocks across, current programs highlighted with a
"Now" indicator line down the guide. Dark, calm, cable-guide-familiar but
modern.
**Covers:** planned v2 feature; desktop; variant — "Live now" row on the
home screen instead of the full guide.
**Key elements:** the guide is a stretch goal (v2) — keep this sketch light;
a "Watch" button per current program; EPG data source is future work.
