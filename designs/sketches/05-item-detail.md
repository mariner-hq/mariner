# 05 — Item Detail

Detail surfaces for movies, TV shows, episodes, albums, and artists —
hero layout, metadata, cast/crew, action bar. Backend shipped (MAR-012/
014/017/018/020/022/024/025). The match-confidence banner (MAR-076),
one-tap re-match (MAR-087), and bulk metadata edit (MAR-068) are planned.

---

**P5.1 — Movie detail**
**Prompt:** A cinematic detail page: a full-width hero backdrop with a dark
gradient, the poster on the left, and to its right the title, year, runtime,
rating badge and content-rating tag, a short overview, genre chips, and an
action bar — primary "Play" (or "Resume from 12:34"), plus favorite,
download, add-to-collection, and share icons. Below: a "Cast" row of
circular headshots with names, and a "More like this" poster row.
**Covers:** shipped; desktop; variants — favorited state (heart filled),
resume state (button reads "Resume"), mobile (stacked hero, actions in a
bottom row).
**Key elements:** every action in the bar is one click; cast names link to
their person page; the overview falls back to a filename-derived title
gracefully when metadata is missing.

**P5.2 — TV show detail**
**Prompt:** A show detail page: hero backdrop with the show's key art, title,
year/rating/status line, overview, and the same action bar. Below: a season
selector (dropdown or tabs), then an episode list — each episode a compact
landscape row with thumbnail, number, title, runtime, a watch-state
indicator (watched checkmark / progress bar), and a play button on hover.
The next unwatched episode has a subtle "Next up" highlight.
**Covers:** shipped (MAR-017); desktop; variant — episode list with "Play
all" for the season.
**Key elements:** season switch preserves scroll position; episode rows show
resume progress; the "next up" highlight links to playback of that episode.

**P5.3 — Episode detail**
**Prompt:** A focused episode page: a wide 16:9 still as the hero, episode
number + title, season/show breadcrumb, overview, and a primary "Play" /
"Resume" button plus favorite and download icons. Below, the previous/next
episode thumbnails as simple navigation cards.
**Covers:** shipped; desktop + mobile.
**Key elements:** next-episode card doubles as the continue path (the same
logic as next-up); a "Back to season" affordance is visible.

**P5.4 — Album detail (music)**
**Prompt:** A music album page: large square cover on the left, album title,
artist, year, and a "Play" + "Shuffle" pair of buttons, with the track list
below — number, title, duration, and hover play. The active track shows a
small equalizer animation. A bottom player bar with cover art and progress
persists while music plays.
**Covers:** shipped (MAR-018); desktop; variant — artist page: headshot or
monogram, bio line, album grid, top tracks.
**Key elements:** tracks are 1:1 with the backend album items; clicking a
track plays it in place without leaving the page.

**P5.5 — Metadata match confidence banner (planned, MAR-076)**
**Prompt:** The movie detail page with a slim banner between the hero and the
content: a small alert glyph and "We matched this automatically — does it
look right?" with two quiet actions: "Looks right" and "Choose a different
match". The banner is calm, not alarming — amber accent, not red.
**Covers:** planned feature (backed by the shipped `needs_review` flag,
MAR-024); desktop; variant — the same banner on a show/episode detail.
**Key elements:** appears only on items auto-matched with ambiguity; "Looks
right" clears it permanently; "Choose a different match" opens the
re-match dialog (P5.6); it must not cover the action bar.

**P5.6 — One-tap fix / re-match dialog (planned, MAR-087)**
**Prompt:** A modal over the dimmed detail page: "Find the right match" with
a search field pre-filled with the filename-derived title and a list of
provider matches — each row a small poster thumbnail, title, year, and a
"Select" action. The current match sits at the top marked "Current".
**Covers:** planned feature; desktop + mobile.
**Key elements:** selecting a match re-runs enrichment for that item
(one tap, no further forms); cancel returns unchanged; no network status
drama — failures are plain-language (P16.5).

**P5.7 — Metadata override editor**
**Prompt:** The detail page with an "Edit details" sheet open: a form of
overrideable fields — title, year, overview, poster, genres — each showing
the provider value with a "Use custom" toggle that reveals an input; each
row has a "Reset to provider" affordance once edited. A "Save" and "Discard"
bar at the bottom.
**Covers:** shipped (MAR-012 overrides); desktop; variant — a "customized"
badge on the detail page fields that were overridden.
**Key elements:** edits are non-destructive — the provider value is never
lost, only overridden; empty/cleared overrides fall back to provider data;
save is one action, not per-field.

**P5.8 — Bulk metadata edit (planned, MAR-068)**
**Prompt:** A library grid in selection mode: checkboxes on card corners, a
top bar reading "12 selected", and a batch action bar — "Add genre",
"Change rating", "Add to collection", "Clear". Tapping an action opens a
small form applying to all selected items, with a summary line
("This applies to 12 items").
**Covers:** planned feature; admin; desktop.
**Key elements:** selection mode is entered from the grid toolbar; the
batch bar replaces the normal toolbar while active; a "Done" button exits
selection.

**P5.9 — Related-content row (part of detail pages)**
**Prompt:** The bottom of any detail page: a "More like this" horizontal row
of poster cards sharing genre/actor connections, identical in style to home
rows. When empty, the row simply doesn't render — the page ends cleanly
after the cast section.
**Covers:** shipped (browse by genre/people provides the data); desktop.
**Key elements:** recommendations are derived from real links (genres,
cast), not a black box; hover reveals quick play.
