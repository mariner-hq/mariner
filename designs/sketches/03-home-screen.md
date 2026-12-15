# 03: Home Screen

The landing surface: content rows, continue-watching, and the planned
smart-ordering / resurfacing / shuffle / digest / custom-row features.
Continue-watching backend is shipped (MAR-025); row configuration and the
resurfacing features are planned (MAR-054, MAR-055, MAR-080, MAR-085,
MAR-099).

---

**P3.1, Home, populated rows (default state)**
**Prompt:** A quiet cinematic Home in Mariner navy, neutral surfaces and
sea-glass. A welcome heading leads into Watch, Listen and Together cards.
The lead watch card is wide, the listening card centers square artwork,
and the room card states whether a room is live or waiting. Omit cards that
have no supported action. Continue with the horizontal rails specified in
[the design system](../design-system.md#11-layouts).
**Covers:** standard user with an active library, desktop; variants, kid
profile (simplified rows), empty-ish library (rows thin out gracefully).
**Key elements:** keep server order and avoid the same promoted item in its
source row. No timed rotation. On phones the watch card leads, with Listen
and Together sharing the following row only if both fit. See the
[Hearth migration guide](../hearth-migration.md) for sizing and fallbacks.

**P3.2, Home, empty library**
**Prompt:** The same shell with no poster cards anywhere. Centered, friendly
empty state: the Port Light lighthouse, a headline like "Your
library is waiting", and one clear action, for the admin "Add your first
library", for a standard user "Ask the server owner to add content". No
gloom; the dark backdrop feels like a quiet room, not an error.
**Covers:** fresh install / no libraries; admin vs standard-user copy;
desktop + mobile.
**Key elements:** the single action is the whole point of the screen; no
cryptic "no items found" language; the admin action opens the library
setup flow (P11.2 / P15.2).

**P3.3, Continue-watching row**
**Prompt:** A close-up of a "Continue watching" row: three wide landscape
cards, each showing a still from the title, a slim progress bar along the
bottom edge, and a small time-remaining badge ("12 min left"). The first
card is hovered, showing a centered play button.
**Covers:** shipped backend (MAR-025), desktop; variant, partially
completed vs nearly-done progress; mobile horizontal scroll.
**Key elements:** resume position is visible at a glance; clicking plays
from the saved position; finished items leave the row.

**P3.4, "On this day" resurfacing (planned, MAR-055)**
**Prompt:** A home row that feels like a memory: a header "On this day ,
July 12" with a small calendar icon, and a row of home-video / movie cards
framed with a nostalgic warm tint on their thumbnails. A short caption under
each: "From 3 years ago".
**Covers:** planned feature; desktop; variant, an anniversary card at the
top of the row when a match is strong.
**Key elements:** row appears only when content matches the date; tapping
plays normally; the warm tint is a thumb overlay, not a recolored UI.

**P3.5, "What's new" weekly digest (planned, MAR-080)**
**Prompt:** A single editorial card near the top of the home screen: a wide
banner titled "This week in your library" with a 2×3 collage of recently
added posters, a line of plain-language copy ("8 new movies, 2 new shows, 3
albums"), and a "Browse what's new" button.
**Covers:** planned feature; desktop; variant, compact card on mobile.
**Key elements:** digest is auto-generated weekly, never spammy; one tap
opens the recent-additions view; it's dismissible.

**P3.6, "Surprise me" movie-night shuffle (planned, MAR-085)**
**Prompt:** A playful-but-calm home card: "Movie night? Surprise me" with a
dice/shuffle motif in the accent color, sitting at the end of the favorites
row. Hover shows a gentle animation hint (cards fanning out).
**Covers:** planned feature; desktop; variant, the queue view it opens: a
short "Tonight's lineup" card stack with a shuffle-again action.
**Key elements:** one tap builds a queue and starts the first title; the
lineup is re-rollable; kid profiles only shuffle their allowed catalog.

**P3.7, Custom home row builder (planned, MAR-099)**
**Prompt:** A settings panel showing the home screen as an editable list of
rows: each row is a card with its title, source (library, genre, smart
playlist, or "recently added"), a drag handle, and a show/hide toggle. A
"Add row" button at the bottom, and a live preview strip at the top showing
how the home screen will look.
**Covers:** planned feature; admin or per-profile, desktop.
**Key elements:** rows are reorderable by drag; available row sources match
real data (libraries, smart playlists, favorites, continue-watching); the
preview updates live; per-profile, not just global.

**P3.8, Kid-mode home (planned, MAR-081)**
**Prompt:** The kid shell (P2.3) with content: large, friendly poster cards
in two or three rows, "Movies you can watch", "Shows", "Favorites", with
generous spacing and soft colors. No ratings text anywhere; just art and
simple titles.
**Covers:** planned feature; kid profile; desktop + tablet.
**Key elements:** only allowed-rating content renders; a small lock icon in
the top corner opens the PIN gate (P1.6) for the adult browsing alongside.
