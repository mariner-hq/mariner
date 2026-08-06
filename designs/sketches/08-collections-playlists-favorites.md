# 08 — Collections, Smart Playlists & Favorites

Curated groups of content. Collections (MAR-016, manual, reorderable),
smart playlists (MAR-026, rule-based), and favorites/watchlist (MAR-022) —
all backend shipped.

---

**P8.1 — Collections grid**
**Prompt:** A page of collection cards: each card is a 2×2 collage of its
items' posters with the collection name and item count overlaid at the
bottom ("Sci-Fi Favorites · 12"). Cards are rounded with soft shadows; an
empty collections page shows a friendly "No collections yet" with a "Create
collection" button.
**Covers:** shipped; desktop; variant — mobile two-column grid.
**Key elements:** the collage reflects real contents (first 4 items); an
overflow menu on each card (rename, delete); admin/owner-only actions are
hidden for viewers who can't edit.

**P8.2 — Collection detail (with reorder)**
**Prompt:** A collection page: header with name, count, and edit actions,
then a poster grid where, in edit mode, each card gains a drag handle and a
remove X. A dashed "Add items" tile sits at the end of the grid. A save
bar is pinned at the bottom while editing.
**Covers:** shipped (reorder endpoint exists); desktop; variant — read-only
view for non-editors (no handles, no X).
**Key elements:** reordering is drag-and-drop with smooth reflow; "Add
items" opens the picker (P8.3); edits are saved as one action (the API
accepts a full order payload).

**P8.3 — Add-items picker**
**Prompt:** A modal with two panes: left, a searchable list of all items
(checkboxes or add buttons); right, a live "Selected (5)" summary with a
"Done" button. The list groups by type (Movies, Shows, Music) with
thumbnails.
**Covers:** shipped; desktop; variant — mobile single-pane with a bottom
"Add N items" bar.
**Key elements:** search filters the picker; already-in-collection items
are marked; adding is instant and stays within the modal until "Done".

**P8.4 — Smart playlist builder (rule editor)**
**Prompt:** A form for a saved query: a name field at top, then a vertical
stack of rule rows, each a row of three controls — field (Genre, Year,
Rating, Added within, Watched, Type, Title), operator (matches the field:
is / is not / greater than / less than), and value (text, number, or
dropdown). A "Add rule" ghost button below the stack, an "All rules must
match (AND)" note, and a live preview strip at the bottom showing matching
item count and the first few posters updating as rules change. Save/
Cancel bar at the end.
**Covers:** shipped (rules model + evaluation); desktop; variant — mobile
stacked rows with full-width controls.
**Key elements:** only valid field/operator combinations are offered (no
dead controls); the preview count updates live; rules are AND-only in v1 —
don't design an OR builder.

**P8.5 — Smart playlist detail**
**Prompt:** A playlist page: name, a small "auto-updating" badge with a
tooltip ("This list updates itself as your library changes"), the rule
summary in muted text ("Genre: Sci-Fi · Rating ≥ 7"), an edit button, and
the evaluated poster grid below. Empty evaluation shows "No items match
these rules yet".
**Covers:** shipped; desktop + mobile.
**Key elements:** the page reads like a saved view, not a static list; edit
opens the builder (P8.4) pre-filled; delete lives in an overflow menu with
a confirm.

**P8.6 — Favorites / watchlist page**
**Prompt:** A clean grid page titled "Favorites" with a subtitle line
("Your watchlist"), showing favorited items as standard poster cards with
filled heart indicators. An empty state shows a heart illustration and
"Nothing saved yet — tap the heart on any title to keep it here."
**Covers:** shipped (favorites endpoints); desktop; variant — a
"favorited" heart toggle visible on hover of any card app-wide.
**Key elements:** unfavoriting from this page removes the card instantly
(optimistic); ordering is newest-first per the API.

**P8.7 — Item overflow menu (shared component)**
**Prompt:** A floating menu opened from a card's "⋯" icon: Play, Resume
(if in progress), Favorite / Unfavorite (heart toggles label), Add to
collection, Download, Share (copies a link), and "Fix match" (planned,
MAR-087) at the bottom with a small wrench glyph. The menu is dark,
rounded, with a short header showing the item title and a thumbnail.
**Covers:** shipped actions; desktop; variant — on mobile the menu opens
as a bottom sheet.
**Key elements:** the menu is the single home of per-item actions across
all grids — identical everywhere; destructive actions (none here except
unfavoriting) are separated visually; parentally-restricted items hide
menu actions that would leak their existence.
