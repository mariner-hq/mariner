# 06 — Search

Global search across the whole library. Backend shipped (MAR-015,
`GET /search?q=&type=` — substring matching, grouped by type).

---

**P6.1 — Search bar (focused)**
**Prompt:** The top-bar search field with focus: a dark dropdown panel
unfolds beneath it with a "Best match" hero result (poster + title + year,
slightly larger than the rest) and a compact list of other results grouped
under small type labels (Movies, Shows, Music, People). A keyboard hint
("↑↓ to navigate, Enter to open") sits at the panel's footer in muted type.
**Covers:** standard user, desktop; variant — empty query state showing
recent searches or popular genres instead of results.
**Key elements:** typing filters live; the first result is always
Enter-able; a "See all results" link leads to the results page (P6.2);
parental filtering already applies server-side — results never show locked
titles.

**P6.2 — Search results page**
**Prompt:** A full results page: the query as a large title ("Results for
“dune”"), a total count line, and results grouped in sections — Movies
(poster grid), Shows, Music, People — each section collapsible. Pagination
is quiet at the bottom. The page keeps the standard top bar and rail.
**Covers:** standard user, desktop; variants — results with only one type
present (single section), mobile single-column.
**Key elements:** type filters (P6.3) live at the top; counts per section;
empty sections hide entirely rather than showing headers with nothing.

**P6.3 — Search filters**
**Prompt:** The results page with a filter row active: type chips (All,
Movies, Shows, Music, People), a genre dropdown, and a year/rating range
widget. One chip is filled; the grid below narrows accordingly. Clean,
compact, dark.
**Covers:** standard user, desktop; variant — filters collapsed into a
single "Filter" button on mobile opening a bottom sheet.
**Key elements:** filters combine (type + genre + year); reset is one tap;
filtered counts update on the page, not just the grid.

**P6.4 — Search empty & error states**
**Prompt:** Two frames side by side: (1) no results — a quiet illustration
(magnifying glass over waves), "No matches for “xyzzy”", and a suggestion
line "Try a different spelling or a shorter title"; (2) a search error — the
same space with a plain-language message "Search is unavailable right now"
and a "Try again" button. Both calm, no red alarms.
**Covers:** standard user, desktop; variant — mobile.
**Key elements:** the no-results state offers next steps, not dead ends; the
error state always carries retry; server errors never render as "no
results" (they're distinct states).
